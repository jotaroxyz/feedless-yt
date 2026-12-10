//! Bounded, in-memory image loading. Use one cache per egui context.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Cursor, Read},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};

use egui::{ColorImage, TextureHandle, TextureOptions};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::{blocking::Client, redirect::Policy};
use url::Url;

const QUEUE_CAPACITY: usize = 16;
const MAX_DOWNLOAD_BYTES: usize = 4 * 1024 * 1024;
const MAX_DIMENSION: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TEXTURE_SIDE: u32 = 640;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CACHED_IMAGES: usize = 200;

#[derive(Default)]
pub struct ImageCache {
    entries: HashMap<String, Entry>,
    access_order: VecDeque<String>,
    worker: Option<Worker>,
    next_request_id: u64,
}

enum Entry {
    Pending(u64),
    Ready(TextureHandle),
    Failed,
}

struct Job {
    url: String,
    id: u64,
}

struct Completed {
    job: Job,
    image: Option<ColorImage>,
}

struct Worker {
    jobs: SyncSender<Job>,
    results: Receiver<Completed>,
}

impl ImageCache {
    #[cfg(test)]
    pub(super) fn insert_texture(&mut self, url: &str, texture: TextureHandle) {
        self.entries.insert(url.to_owned(), Entry::Ready(texture));
        self.touch_url(url);
    }

    /// Return a cloned texture handle, or queue a missing URL without blocking.
    /// Pending, failed, and temporarily unqueued images all return `None`.
    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<TextureHandle> {
        let entry_ready = self.entries.get(url).and_then(|e| match e {
            Entry::Ready(t) => Some(t.clone()),
            _ => None,
        });
        if entry_ready.is_some() {
            self.touch_url(url);
            return entry_ready;
        }
        if self.entries.contains_key(url) {
            // Pending or Failed
            return None;
        }

        let worker = self.worker.get_or_insert_with(|| Worker::new(ctx.clone()));
        let id = self.next_request_id;
        let job = Job {
            url: url.to_owned(),
            id,
        };
        if worker.jobs.try_send(job).is_ok() {
            self.entries.insert(url.to_owned(), Entry::Pending(id));
            self.next_request_id = self.next_request_id.wrapping_add(1);
        }
        None
    }

    /// Call once per UI update to upload results for requests still in the cache.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let mut completed_jobs = Vec::new();
        while let Ok(completed) = worker.results.try_recv() {
            completed_jobs.push(completed);
        }
        for completed in completed_jobs {
            let url = completed.job.url;
            let Some(entry) = self.entries.get_mut(&url) else {
                continue;
            };
            // A removed URL may have been requested again before its old result arrived.
            if !matches!(&*entry, Entry::Pending(id) if *id == completed.job.id) {
                continue;
            }
            *entry = match completed.image {
                Some(image) => {
                    Entry::Ready(ctx.load_texture(url.clone(), image, TextureOptions::LINEAR))
                }
                None => Entry::Failed,
            };
            self.touch_url(&url);
            self.evict_if_needed();
        }
    }

    /// Keep the current feed/profile URLs, including images not presently drawn.
    /// Removed failures can be retried; removed pending results will be discarded.
    pub fn retain(&mut self, urls: impl Iterator<Item = String>) {
        let urls: HashSet<String> = urls.collect();
        self.entries.retain(|url, _| urls.contains(url));
        self.access_order.retain(|url| urls.contains(url));
    }

    fn touch_url(&mut self, url: &str) {
        if let Some(pos) = self.access_order.iter().position(|u| u == url) {
            self.access_order.remove(pos);
        }
        self.access_order.push_back(url.to_owned());
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > MAX_CACHED_IMAGES {
            if let Some(oldest) = self.access_order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

impl Worker {
    fn new(ctx: egui::Context) -> Self {
        let (jobs, job_rx) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let (result_tx, results) = mpsc::sync_channel(QUEUE_CAPACITY);
        // No join on drop: closed endpoints wake the worker; an active fetch times out.
        // If spawning fails, the disconnected job channel leaves URLs retryable.
        let _ = thread::Builder::new()
            .name("image-cache".to_owned())
            .spawn(move || {
                let client = Client::builder()
                    .timeout(REQUEST_TIMEOUT)
                    .connect_timeout(REQUEST_TIMEOUT)
                    .redirect(Policy::custom(|attempt| {
                        if attempt.url().scheme() != "https" {
                            attempt.error("image redirects must use HTTPS")
                        } else if attempt.previous().len() > 10 {
                            attempt.error("too many image redirects")
                        } else {
                            attempt.follow()
                        }
                    }))
                    .build()
                    .ok();

                while let Ok(job) = job_rx.recv() {
                    let image = client
                        .as_ref()
                        .and_then(|client| fetch_image(client, &job.url));
                    if result_tx.send(Completed { job, image }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        Self { jobs, results }
    }
}

fn https_url(url: &str) -> Option<Url> {
    let url = Url::parse(url).ok()?;
    (url.scheme() == "https" && url.host_str().is_some()).then_some(url)
}

fn fetch_image(client: &Client, url: &str) -> Option<ColorImage> {
    let response = client
        .get(https_url(url)?)
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_DOWNLOAD_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    response
        .take((MAX_DOWNLOAD_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    decode_image(&bytes)
}

fn decode_image(bytes: &[u8]) -> Option<ColorImage> {
    if bytes.len() > MAX_DOWNLOAD_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let image = if image.width() > MAX_TEXTURE_SIDE || image.height() > MAX_TEXTURE_SIDE {
        image.thumbnail(MAX_TEXTURE_SIDE, MAX_TEXTURE_SIDE)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let pixels = image::RgbaImage::from_pixel(width, height, image::Rgba([12, 34, 56, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    // Supplying channels avoids creating a worker or making network requests in tests.
    fn cache_with_channels() -> (ImageCache, Receiver<Job>, SyncSender<Completed>) {
        let (jobs, job_rx) = mpsc::sync_channel(1);
        let (result_tx, results) = mpsc::sync_channel(1);
        let cache = ImageCache {
            worker: Some(Worker { jobs, results }),
            ..ImageCache::default()
        };
        (cache, job_rx, result_tx)
    }

    #[test]
    fn decodes_tiny_png() {
        let image = decode_image(&png(1, 1)).unwrap();
        assert_eq!(image.size, [1, 1]);
        assert_eq!(image.pixels, vec![egui::Color32::from_rgb(12, 34, 56)]);
    }

    #[test]
    fn rejects_oversized_bytes() {
        let mut bytes = png(1, 1);
        bytes.resize(MAX_DOWNLOAD_BYTES, 0);
        assert!(decode_image(&bytes).is_some());
        bytes.push(0);
        assert!(decode_image(&bytes).is_none());
    }

    #[test]
    fn rejects_oversized_dimensions() {
        assert!(decode_image(&png(MAX_DIMENSION + 1, 1)).is_none());
        assert!(decode_image(&png(1, MAX_DIMENSION + 1)).is_none());
    }

    #[test]
    fn resizes_before_texture_conversion() {
        assert_eq!(decode_image(&png(1280, 2)).unwrap().size, [640, 1]);
        assert_eq!(decode_image(&png(2, 1280)).unwrap().size, [1, 640]);
    }

    #[test]
    fn rejects_invalid_urls_and_unsupported_schemes() {
        assert!(https_url("https://example.com/image.png").is_some());
        for url in [
            "not a URL",
            "/relative/image.png",
            "https://",
            "http://example.com/image.png",
            "ftp://example.com/image.png",
            "file:///image.png",
            "data:image/png;base64,AA==",
        ] {
            assert!(https_url(url).is_none(), "accepted {url}");
        }
    }

    #[test]
    fn full_queue_does_not_cache_missing_url() {
        let (mut cache, jobs, _results) = cache_with_channels();
        let ctx = egui::Context::default();
        assert!(cache.get(&ctx, "https://example.com/a.png").is_none());
        assert!(cache.get(&ctx, "https://example.com/b.png").is_none());
        assert!(!cache.entries.contains_key("https://example.com/b.png"));
        let _ = jobs.try_recv().unwrap();
        assert!(cache.get(&ctx, "https://example.com/b.png").is_none());
        assert!(cache.entries.contains_key("https://example.com/b.png"));
    }

    #[test]
    fn failures_are_cached() {
        let (mut cache, jobs, results) = cache_with_channels();
        let ctx = egui::Context::default();
        let url = "https://example.com/image.png";
        assert!(cache.get(&ctx, url).is_none());
        let job = jobs.try_recv().unwrap();
        assert!(results.send(Completed { job, image: None }).is_ok());
        cache.poll(&ctx);
        assert!(cache.get(&ctx, url).is_none());
        assert!(matches!(cache.entries.get(url), Some(Entry::Failed)));
        assert!(matches!(jobs.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn ignores_removed_and_stale_results_then_returns_cloned_handles() {
        let (mut cache, jobs, results) = cache_with_channels();
        let ctx = egui::Context::default();
        let url = "https://example.com/image.png";
        assert!(cache.get(&ctx, url).is_none());
        let old_job = jobs.try_recv().unwrap();
        cache.retain(std::iter::empty());
        assert!(results
            .send(Completed {
                job: old_job,
                image: None
            })
            .is_ok());
        cache.poll(&ctx);
        assert!(cache.entries.is_empty());

        assert!(cache.get(&ctx, url).is_none());
        let stale_job = jobs.try_recv().unwrap();
        cache.retain(std::iter::empty());
        assert!(cache.get(&ctx, url).is_none());
        let current_job = jobs.try_recv().unwrap();
        assert!(results
            .send(Completed {
                job: stale_job,
                image: None
            })
            .is_ok());
        cache.poll(&ctx);
        assert!(matches!(cache.entries.get(url), Some(Entry::Pending(_))));
        assert!(results
            .send(Completed {
                job: current_job,
                image: decode_image(&png(1, 1)),
            })
            .is_ok());
        cache.poll(&ctx);
        let first = cache.get(&ctx, url).unwrap();
        let second = cache.get(&ctx, url).unwrap();
        assert_eq!(first.id(), second.id());
        cache.retain(std::iter::once(url.to_owned()));
        assert!(cache.get(&ctx, url).is_some());
        cache.retain(std::iter::empty());
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn lru_eviction_respects_max_cached_images() {
        let (mut cache, _jobs, results) = cache_with_channels();
        let ctx = egui::Context::default();

        // Fill cache beyond MAX_CACHED_IMAGES
        for i in 0..MAX_CACHED_IMAGES + 10 {
            let url = format!("https://example.com/img{}.png", i);
            cache.get(&ctx, &url);
            let job = _jobs.try_recv().unwrap();
            results
                .send(Completed {
                    job,
                    image: decode_image(&png(1, 1)),
                })
                .unwrap();
            cache.poll(&ctx);
        }

        // Cache should not exceed MAX_CACHED_IMAGES
        assert!(cache.entries.len() <= MAX_CACHED_IMAGES);

        // Oldest entries should be evicted
        assert!(!cache.entries.contains_key("https://example.com/img0.png"));
        assert!(!cache.entries.contains_key("https://example.com/img5.png"));
        // Newest entries should remain
        assert!(cache.entries.contains_key(&format!(
            "https://example.com/img{}.png",
            MAX_CACHED_IMAGES + 9
        )));
    }
}
