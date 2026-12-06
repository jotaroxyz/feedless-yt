use crate::model::{sort_videos, valid_channel_id, validate_video_id, Video};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use quick_xml::{escape::unescape, events::Event, Reader, XmlVersion};
use reqwest::{blocking::Client, redirect::Policy};
use std::{
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use url::Url;

const MAX_BODY: usize = 1024 * 1024;
const MAX_PER_CHANNEL: usize = 15;
const WORKERS: usize = 4;

#[derive(Clone, Debug)]
pub(super) struct FeedResult {
    pub videos: Vec<Video>,
    pub successful_channels: usize,
    pub failed_channels: usize,
}

pub(super) fn feed_client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5))
        .redirect(Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" {
                attempt.error("feed redirects must use HTTPS")
            } else if attempt.previous().len() >= 5 {
                attempt.error("too many feed redirects")
            } else {
                attempt.follow()
            }
        }))
        .build()?)
}

pub(super) fn fetch_feed(
    client: &Client,
    selected: &[String],
    cancelled: &AtomicBool,
) -> FeedResult {
    fetch_grouped(selected, cancelled, |id| fetch_channel(client, id))
}

fn fetch_grouped(
    selected: &[String],
    cancelled: &AtomicBool,
    fetch: impl Fn(&str) -> Result<Vec<Video>> + Sync,
) -> FeedResult {
    let mut results = Vec::new();
    for group in selected.chunks(WORKERS) {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        results.extend(thread::scope(|scope| {
            let workers: Vec<_> = group.iter().map(|id| scope.spawn(|| fetch(id))).collect();
            workers
                .into_iter()
                .map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|_| Err(anyhow!("feed worker failed")))
                })
                .collect::<Vec<_>>()
        }));
    }
    aggregate(results)
}

fn channel_feed_url(channel_id: &str) -> Result<Url> {
    let suffix = channel_id
        .strip_prefix("UC")
        .filter(|suffix| suffix.len() == 22 && valid_channel_id(suffix))
        .ok_or_else(|| anyhow!("invalid channel ID"))?;
    let mut url = Url::parse("https://www.youtube.com/feeds/videos.xml")?;
    // youtube's UULF uploads playlist contains the channel's videos without shorts or live streams.
    url.query_pairs_mut()
        .append_pair("playlist_id", &format!("UULF{suffix}"));
    Ok(url)
}

fn fetch_channel(client: &Client, channel_id: &str) -> Result<Vec<Video>> {
    let response = client
        .get(channel_feed_url(channel_id)?)
        .send()?
        .error_for_status()?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        return Err(anyhow!("feed response exceeds size limit"));
    }
    let mut body = Vec::new();
    response
        .take((MAX_BODY + 1) as u64)
        .read_to_end(&mut body)?;
    if body.len() > MAX_BODY {
        return Err(anyhow!("feed response exceeds size limit"));
    }
    parse_feed(
        std::str::from_utf8(&body).context("feed response is not UTF-8")?,
        channel_id,
    )
}

fn aggregate(results: Vec<Result<Vec<Video>>>) -> FeedResult {
    let mut videos = std::collections::HashMap::new();
    let (mut successful_channels, mut failed_channels) = (0, 0);
    for result in results {
        match result {
            Ok(items) => {
                successful_channels += 1;
                for video in items {
                    videos
                        .entry(video.video_id.clone())
                        .and_modify(|existing: &mut Video| {
                            if video.published_at > existing.published_at {
                                *existing = video.clone();
                            }
                        })
                        .or_insert(video);
                }
            }
            Err(_) => failed_channels += 1,
        }
    }
    let mut videos: Vec<_> = videos.into_values().collect();
    sort_videos(&mut videos);
    FeedResult {
        videos,
        successful_channels,
        failed_channels,
    }
}

#[derive(Default)]
struct Entry {
    id: String,
    title: String,
    author: String,
    published: String,
    updated: String,
    thumbnail: Option<String>,
}

#[derive(Clone, Copy)]
enum Field {
    Id,
    Title,
    Author,
    Published,
    Updated,
}

pub(super) fn parse_feed(input: &str, channel_id: &str) -> Result<Vec<Video>> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().check_end_names = true;
    let (mut root_seen, mut root_closed, mut depth) = (false, false, 0_usize);
    let (mut current, mut active) = (None, None);
    let (mut videos, mut entries) = (Vec::new(), 0);
    loop {
        match reader.read_event()? {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref()).to_vec();
                if depth == 0 {
                    if root_seen || name != b"feed" {
                        return Err(anyhow!("response is not one Atom feed"));
                    }
                    root_seen = true;
                }
                depth += 1;
                if name == b"entry" {
                    entries += 1;
                    if entries <= MAX_PER_CHANNEL {
                        current = Some(Entry::default());
                    }
                } else if let Some(entry) = current.as_mut() {
                    if name == b"thumbnail" {
                        for attribute in start.attributes() {
                            let attribute = attribute?;
                            if local_name(attribute.key.as_ref()) == b"url" {
                                entry.thumbnail = Some(
                                    attribute
                                        .decoded_and_normalized_value(
                                            XmlVersion::Implicit1_0,
                                            reader.decoder(),
                                        )?
                                        .into_owned(),
                                );
                            }
                        }
                    }
                    if let Some(field) = field(&name) {
                        active = Some((field, depth, String::new()));
                    }
                }
            }
            Event::Empty(start) => {
                let name = local_name(start.name().as_ref()).to_vec();
                if depth == 0 {
                    if root_seen || name != b"feed" {
                        return Err(anyhow!("response is not one Atom feed"));
                    }
                    root_seen = true;
                    root_closed = true;
                }
                if name == b"thumbnail" {
                    if let Some(entry) = current.as_mut() {
                        for attribute in start.attributes() {
                            let attribute = attribute?;
                            if local_name(attribute.key.as_ref()) == b"url" {
                                entry.thumbnail = Some(
                                    attribute
                                        .decoded_and_normalized_value(
                                            XmlVersion::Implicit1_0,
                                            reader.decoder(),
                                        )?
                                        .into_owned(),
                                );
                            }
                        }
                    }
                }
            }
            Event::Text(text) => {
                if let Some((_, _, value)) = active.as_mut() {
                    value.push_str(&text.decode()?);
                }
            }
            Event::GeneralRef(reference) => {
                if let Some((_, _, value)) = active.as_mut() {
                    let reference = reference.decode()?;
                    value.push_str(&unescape(&format!("&{reference};"))?);
                }
            }
            Event::CData(text) => {
                if let Some((_, _, value)) = active.as_mut() {
                    value.push_str(&text.decode()?);
                }
            }
            Event::End(end) => {
                if depth == 0 {
                    return Err(anyhow!("unexpected closing tag in feed"));
                }
                let name = local_name(end.name().as_ref()).to_vec();
                if active
                    .as_ref()
                    .is_some_and(|(_, field_depth, _)| *field_depth == depth)
                {
                    let (field, _, value) = active.take().unwrap();
                    if let Some(entry) = current.as_mut() {
                        if field_matches(&name, field) {
                            match field {
                                Field::Id => entry.id = value,
                                Field::Title => entry.title = value,
                                Field::Author => entry.author = value,
                                Field::Published => entry.published = value,
                                Field::Updated => entry.updated = value,
                            }
                        }
                    }
                }
                if name == b"entry" {
                    if let Some(entry) = current.take() {
                        if entries <= MAX_PER_CHANNEL {
                            if let Some(video) = into_video(entry, channel_id) {
                                videos.push(video);
                            }
                        }
                    }
                    active = None;
                }
                depth -= 1;
                if depth == 0 {
                    root_closed = true;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_seen || !root_closed || depth != 0 {
        return Err(anyhow!("response is not a complete Atom feed"));
    }
    Ok(videos)
}

fn field(name: &[u8]) -> Option<Field> {
    match name {
        b"videoId" => Some(Field::Id),
        b"title" => Some(Field::Title),
        b"name" => Some(Field::Author),
        b"published" => Some(Field::Published),
        b"updated" => Some(Field::Updated),
        _ => None,
    }
}

fn field_matches(name: &[u8], field: Field) -> bool {
    matches!(
        (name, field),
        (b"videoId", Field::Id)
            | (b"title", Field::Title)
            | (b"name", Field::Author)
            | (b"published", Field::Published)
            | (b"updated", Field::Updated)
    )
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

fn into_video(entry: Entry, channel_id: &str) -> Option<Video> {
    let video_id = entry.id.trim().to_owned();
    if validate_video_id(&video_id).is_err() {
        return None;
    }
    let published = DateTime::parse_from_rfc3339(entry.published.trim())
        .or_else(|_| DateTime::parse_from_rfc3339(entry.updated.trim()))
        .ok()?
        .with_timezone(&Utc);
    let thumbnail_url = entry
        .thumbnail
        .filter(|value| {
            Url::parse(value)
                .is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("i.ytimg.com"))
        })
        .or_else(|| Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")));
    Some(Video {
        video_id,
        channel_id: channel_id.into(),
        title: if entry.title.trim().is_empty() {
            "Untitled video".into()
        } else {
            entry.title.trim().to_owned()
        },
        channel_title: if entry.author.trim().is_empty() {
            channel_id.into()
        } else {
            entry.author.trim().to_owned()
        },
        published_at: published,
        thumbnail_url,
        duration: None,
        view_count: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, date: &str, title: &str) -> String {
        format!("<entry><yt:videoId>{id}</yt:videoId><title>{title}</title><published>{date}</published><author><name>Channel</name></author></entry>")
    }

    #[test]
    fn channel_feed_requests_only_the_videos_playlist() {
        let url = channel_feed_url("UC0123456789abcdefghijkl").unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.youtube.com/feeds/videos.xml?playlist_id=UULF0123456789abcdefghijkl",
        );
        assert!(channel_feed_url("UC_-23456789abcdefghijkl").is_ok());
        for invalid in [
            "",
            "UC",
            "channel-a",
            "UU0123456789abcdefghijkl",
            "UC0123456789abcdefghijk",
            "UC0123456789abcdefghijklm",
            "UC0123456789abcdefghijk/",
            "UC0123456789abcdefghijé",
        ] {
            assert!(channel_feed_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn grouped_fetch_skips_precancelled_and_stops_after_the_active_group() {
        use std::sync::{atomic::AtomicUsize, Barrier};
        let selected: Vec<_> = (0..12).map(|index| index.to_string()).collect();
        let cancelled = AtomicBool::new(true);
        let empty = fetch_grouped(&selected, &cancelled, |_| {
            panic!("precancelled feed must not launch requests")
        });
        assert_eq!((empty.successful_channels, empty.failed_channels), (0, 0));

        cancelled.store(false, Ordering::Relaxed);
        let launches = AtomicUsize::new(0);
        let barrier = Barrier::new(WORKERS);
        let result = fetch_grouped(&selected, &cancelled, |_| {
            launches.fetch_add(1, Ordering::SeqCst);
            cancelled.store(true, Ordering::Relaxed);
            barrier.wait();
            Ok(Vec::new())
        });
        assert_eq!(launches.load(Ordering::SeqCst), WORKERS);
        assert_eq!(result.successful_channels, WORKERS);
        assert_eq!(result.failed_channels, 0);
    }

    #[test]
    fn grouped_fetch_limits_concurrency_and_keeps_partial_results() {
        use std::sync::{atomic::AtomicUsize, Barrier};
        let selected: Vec<_> = (0..12).map(|index| index.to_string()).collect();
        let cancelled = AtomicBool::new(false);
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let barrier = Barrier::new(WORKERS);
        let result = fetch_grouped(&selected, &cancelled, |id| {
            let count = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(count, Ordering::SeqCst);
            barrier.wait();
            active.fetch_sub(1, Ordering::SeqCst);
            if id == "0" {
                Err(anyhow!("offline"))
            } else {
                parse_feed(
                    &format!(
                        "<feed>{}</feed>",
                        entry("Abc_-012345", "2024-01-01T00:00:00Z", id)
                    ),
                    id,
                )
            }
        });
        assert_eq!(peak.load(Ordering::SeqCst), WORKERS);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(
            (result.successful_channels, result.failed_channels),
            (11, 1)
        );
        assert_eq!(result.videos.len(), 1);
    }

    #[test]
    fn parses_namespaces_entities_cdata_and_updated_fallback() {
        let xml = format!(
            "<feed xmlns:yt='urn:yt' xmlns:media='urn:media'>{}<entry><yt:videoId>Abc_-012345</yt:videoId><title><![CDATA[Raw & title]]></title><updated>2024-03-01T00:00:00Z</updated><media:thumbnail url='https://i.ytimg.com/thumb.jpg'/></entry></feed>",
            entry("Xyz_-012345", "2024-02-01T00:00:00Z", "A &amp; B")
        );
        let videos = parse_feed(&xml, "fallback channel").unwrap();
        assert_eq!(videos.len(), 2);
        assert!(videos
            .iter()
            .all(|video| video.channel_id == "fallback channel"));
        assert_eq!(videos[0].title, "A & B");
        assert_eq!(videos[1].title, "Raw & title");
        assert_eq!(
            videos[1].published_at,
            DateTime::parse_from_rfc3339("2024-03-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc)
        );
    }

    #[test]
    fn caps_entries_and_falls_back_to_safe_thumbnail() {
        let xml = (0..20)
            .map(|index| {
                entry(
                    &format!("id{index:09}"),
                    &format!("2024-01-{:02}T00:00:00Z", index + 1),
                    "title",
                )
            })
            .collect::<String>();
        let videos = parse_feed(&format!("<feed>{xml}</feed>"), "channel").unwrap();
        assert_eq!(videos.len(), MAX_PER_CHANNEL);
        assert!(videos[0]
            .thumbnail_url
            .as_deref()
            .unwrap()
            .ends_with("hqdefault.jpg"));
    }

    #[test]
    fn rejects_html_and_malformed_xml() {
        assert!(parse_feed("<html><entry/></html>", "channel").is_err());
        assert!(parse_feed("<feed><entry>", "channel").is_err());
    }

    #[test]
    fn partial_failures_keep_successes_deduplicate_and_sort() {
        let parse =
            |id, date| parse_feed(&format!("<feed>{}</feed>", entry(id, date, id)), "channel");
        let result = aggregate(vec![
            parse("Abc_-012345", "2024-01-01T00:00:00Z"),
            parse("Abc_-012345", "2024-03-01T00:00:00Z"),
            Err(anyhow!("offline")),
            parse("Xyz_-012345", "2024-02-01T00:00:00Z"),
        ]);
        assert_eq!((result.successful_channels, result.failed_channels), (3, 1));
        assert_eq!(result.videos.len(), 2);
        assert_eq!(result.videos[0].video_id, "Abc_-012345");
        let failed = aggregate(vec![Err(anyhow!("offline"))]);
        assert_eq!(failed.successful_channels, 0);
        assert_eq!(failed.failed_channels, 1);
        assert!(failed.videos.is_empty());
    }
}
