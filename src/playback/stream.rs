mod cookies;
mod error;
mod extract;
mod proxy;
mod tracks;

pub(crate) use error::{
    CookieSourceError, ExtractionError, ExtractionFailure, PlaybackError, ProxyError, TrackError,
};

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::io::Write;
#[cfg(windows)]
use std::path::Path;

use reqwest::{cookie::Jar, redirect::Policy, Client};

use crate::data::preferences::CookieSource;
use crate::platform::logging;

#[cfg(not(windows))]
use cookies::default_browser;
#[cfg(windows)]
use cookies::parse_cookies;
use cookies::{cookie_source_label, load_cookies, read_cookie_file, PrivateDirectory};
use extract::{extract_video_info, VideoInfo};
use proxy::Server;
use tracks::{allowed_subtitle_url, allowed_url, select_tracks, TrackSet};

const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
const ERROR_LIMIT: usize = 64 * 1024;
const HEADER_LIMIT: usize = 16 * 1024;
pub(super) const SUBTITLE_LIMIT: usize = 2 * 1024 * 1024;
const WORKERS: usize = 4;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);
const SUBTITLE_TIMEOUT: Duration = Duration::from_secs(20);
const FORBIDDEN_RETRY_DELAY: Duration = Duration::from_secs(6);

pub(crate) struct Media {
    pub page_url: String,
    pub subscriber_count: Option<u64>,
    server: Server,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.server.shutdown();
    }
}

pub(crate) struct PlaybackOptions {
    #[cfg(windows)]
    pub(crate) session_path: Option<PathBuf>,
    pub(crate) media: MediaOptions,
}

pub(crate) struct MediaOptions {
    pub(crate) volume_percent: u8,
    pub(crate) monitor: Option<(u32, u32)>,
}

pub(crate) fn resolve(
    id: &str,
    source: &CookieSource,
    start_seconds: u64,
    background: (u8, u8, u8),
    options: PlaybackOptions,
    cancel: Arc<AtomicBool>,
) -> Result<Media, PlaybackError> {
    crate::data::model::validate_video_id(id)?;
    check_cancel(&cancel)?;
    let source = match source {
        CookieSource::DefaultBrowser => {
            #[cfg(windows)]
            {
                CookieSource::ConnectedBrowser
            }
            #[cfg(not(windows))]
            {
                default_browser(&cancel)?
            }
        }
        other => other.clone(),
    };
    logging::debug(format!(
        "playback resolve video_id={id} source={}",
        cookie_source_label(&source)
    ));
    let plan = CookiePlan::create(source, &cancel)?;
    #[cfg(windows)]
    let plan = {
        plan.load_initial_cookies(options.session_path.as_deref(), &cancel)?;
        plan
    };
    logging::debug(format!("playback extract video_id={id} stage=start"));
    let info = extract_info(id, &plan, &cancel)?;
    let (info, tracks) = extract_tracks(id, info, &plan, &cancel)?;
    serve(
        plan,
        info,
        tracks,
        start_seconds,
        background,
        options.media,
        cancel,
    )
}

struct CookiePlan {
    source: CookieSource,
    directory: Option<PrivateDirectory>,
    jar_path: Option<PathBuf>,
}

impl CookiePlan {
    fn create(source: CookieSource, cancel: &AtomicBool) -> Result<Self, PlaybackError> {
        #[cfg(not(windows))]
        if source == CookieSource::ConnectedBrowser {
            return Err(PlaybackError::Cookies(
                CookieSourceError::ConnectedBrowserUnsupported,
            ));
        }
        let directory = if source == CookieSource::None {
            None
        } else {
            Some(PrivateDirectory::new(cancel)?)
        };
        let jar_path = directory.as_ref().map(|dir| dir.0.join("cookies.txt"));
        Ok(Self {
            source,
            directory,
            jar_path,
        })
    }

    #[cfg(windows)]
    fn load_initial_cookies(
        &self,
        session_path: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<(), PlaybackError> {
        let Some(path) = &self.jar_path else {
            return Ok(());
        };
        let bytes = match &self.source {
            CookieSource::File(original) => {
                let bytes = read_cookie_file(original)?;
                parse_cookies(&bytes)?;
                bytes
            }
            CookieSource::ConnectedBrowser => {
                let session_path = session_path.ok_or_else(|| {
                    logging::debug(
                        "playback cookies unavailable source=remembered_session reason=no_path",
                    );
                    CookieSourceError::SessionUnavailable
                })?;
                let bytes = crate::cookies::cache::load(session_path, Some(cancel))
                    .ok_or_else(|| {
                        logging::debug("playback cookies unavailable source=remembered_session reason=cache_rejected");
                        CookieSourceError::SessionUnavailable
                    })?;
                logging::info("playback cookies loaded source=remembered_session");
                bytes
            }
            _ => b"# Netscape HTTP Cookie File\n".to_vec(),
        };
        write_cookie_file(path, &bytes)?;
        Ok(())
    }
}

#[cfg(windows)]
fn write_cookie_file(path: &Path, bytes: &[u8]) -> Result<(), CookieSourceError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            logging::error(format!(
                "cookie file write failed stage=create {}",
                logging::io_error(&error)
            ));
            CookieSourceError::FileCreate
        })?;
    file.write_all(bytes).map_err(|error| {
        logging::error(format!(
            "cookie file write failed stage=write {}",
            logging::io_error(&error)
        ));
        CookieSourceError::FileWrite
    })
}

fn extract_once(
    id: &str,
    plan: &CookiePlan,
    cancel: &AtomicBool,
) -> Result<VideoInfo, PlaybackError> {
    extract_video_info(
        id,
        &plan.source,
        plan.jar_path.as_deref(),
        plan.directory.as_ref().map(|dir| dir.0.as_path()),
        cancel,
    )
}

fn extract_info(
    id: &str,
    plan: &CookiePlan,
    cancel: &AtomicBool,
) -> Result<VideoInfo, PlaybackError> {
    extract_once(id, plan, cancel)
}

fn selected_tracks(info: &VideoInfo) -> Result<TrackSet, PlaybackError> {
    let (videos, audio, subtitles) = select_tracks(info)?;
    Ok(TrackSet {
        videos,
        audio,
        subtitles,
    })
}

fn needs_cookie_free_retry(source: &CookieSource, tracks: &TrackSet) -> bool {
    *source != CookieSource::None && tracks.audio.is_empty()
}

fn extract_tracks(
    id: &str,
    info: VideoInfo,
    plan: &CookiePlan,
    cancel: &AtomicBool,
) -> Result<(VideoInfo, TrackSet), PlaybackError> {
    let tracks = selected_tracks(&info)?;
    let (info, tracks) = if needs_cookie_free_retry(&plan.source, &tracks) {
        logging::debug(format!(
            "playback extract video_id={id} reason=no_audio_tracks action=retry_guest"
        ));
        let directory = plan.directory.as_ref().map(|dir| dir.0.as_path());
        match extract_video_info(id, &CookieSource::None, None, directory, cancel) {
            Ok(guest) => match selected_tracks(&guest) {
                Ok(guest_tracks) if !guest_tracks.audio.is_empty() => (guest, guest_tracks),
                Ok(_) => {
                    logging::debug(format!(
                        "playback extract video_id={id} reason=guest_no_audio action=keep_original"
                    ));
                    (info, tracks)
                }
                Err(error) => {
                    logging::debug(format!(
                        "playback extract video_id={id} reason=guest_tracks_invalid error={error:?}"
                    ));
                    (info, tracks)
                }
            },
            Err(PlaybackError::Cancelled) => return Err(PlaybackError::Cancelled),
            Err(error) => {
                logging::debug(format!(
                    "playback extract video_id={id} reason=guest_failed error={error:?}"
                ));
                (info, tracks)
            }
        }
    } else {
        (info, tracks)
    };
    logging::debug(format!(
        "playback tracks video_id={id} video={} audio={} subtitle={}",
        tracks.videos.len(),
        tracks.audio.len(),
        tracks.subtitles.len()
    ));
    Ok((info, tracks))
}

fn serve(
    plan: CookiePlan,
    info: VideoInfo,
    tracks: TrackSet,
    start_seconds: u64,
    background: (u8, u8, u8),
    media: MediaOptions,
    cancel: Arc<AtomicBool>,
) -> Result<Media, PlaybackError> {
    let CookiePlan {
        directory,
        jar_path,
        ..
    } = plan;
    let jar = Arc::new(Jar::default());
    if let Some(path) = &jar_path {
        load_cookies(&jar, &read_cookie_file(path)?)?;
    }
    drop(directory);
    let client = playback_http_client(jar)?;
    let subtitle_client = subtitle_http_client()?;
    let background = format!(
        "#{:02x}{:02x}{:02x}",
        background.0, background.1, background.2
    );
    let server = Server::new(
        client,
        subtitle_client,
        tracks,
        start_seconds,
        background,
        MediaOptions {
            volume_percent: media.volume_percent.min(100),
            monitor: media.monitor,
        },
        cancel,
    )?;
    Ok(Media {
        page_url: format!("http://{}/{}/", server.state.host, server.state.token),
        subscriber_count: info.channel_follower_count,
        server,
    })
}

fn playback_http_client(jar: Arc<Jar>) -> Result<Client, PlaybackError> {
    Client::builder()
        .https_only(true)
        .no_proxy()
        .connect_timeout(UPSTREAM_TIMEOUT)
        .read_timeout(UPSTREAM_TIMEOUT)
        .cookie_provider(jar)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !allowed_url(attempt.url()) {
                attempt.error("Playback redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| {
            logging::error(format!(
                "playback http client failed client=media {}",
                crate::platform::net::error_detail(&error)
            ));
            PlaybackError::Proxy(ProxyError::Networking)
        })
}

fn subtitle_http_client() -> Result<Client, PlaybackError> {
    Client::builder()
        .https_only(true)
        .no_proxy()
        .timeout(SUBTITLE_TIMEOUT)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !allowed_subtitle_url(attempt.url()) {
                attempt.error("Playback subtitle redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| {
            logging::error(format!(
                "playback http client failed client=subtitle {}",
                crate::platform::net::error_detail(&error)
            ));
            PlaybackError::Proxy(ProxyError::Networking)
        })
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), PlaybackError> {
    if cancel.load(Ordering::Acquire) {
        return Err(PlaybackError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::cookies::parse_cookies;
    use super::extract::*;
    use super::tracks::*;
    use super::*;
    use crate::app::text;
    use crate::data::preferences::CookieSource;
    use crate::platform::process::{capture, drain};
    use reqwest::cookie::CookieStore;
    use reqwest::header::HeaderMap;
    use serde_json::json;
    use std::{
        fs,
        io::{self, Cursor, Write},
        path::PathBuf,
        process::Command,
        thread,
        time::Instant,
    };
    use url::Url;

    fn format(height: u32, video: &str, audio: &str, url: &str) -> serde_json::Value {
        json!({"height":height, "vcodec":video, "acodec":audio, "url":url, "ext":"webm", "protocol":"https"})
    }

    #[test]
    fn ranking_has_no_resolution_cap_and_combined_is_a_fallback() {
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080,"vp9","none","https://v.googlevideo.com/low"),
            format(4320,"vp9","none","https://v.googlevideo.com/high"),
            format(8640,"av01.0","none","https://v.googlevideo.com/av1"),
            format(0,"none","opus","https://v.googlevideo.com/audio"),
            format(720,"vp9","opus","https://v.googlevideo.com/combined")
        ]}))
        .unwrap();
        let (video, audio) = select_streams(&info).unwrap();
        assert_eq!(video.url.path(), "/high");
        assert_eq!(audio.len(), 1);
        assert_eq!(audio[0].url.path(), "/audio");
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080,"vp9","none","https://v.googlevideo.com/silent"),
            format(720,"vp9","opus","https://v.googlevideo.com/combined")
        ]}))
        .unwrap();
        let (video, audio) = select_streams(&info).unwrap();
        assert_eq!(video.url.path(), "/combined");
        assert!(audio.is_empty());
    }

    #[test]
    fn tracks_list_every_resolution_best_first_and_dedupe_codecs() {
        let mut avc = format(
            720,
            "avc1.4d401f",
            "none",
            "https://v.googlevideo.com/avc720",
        );
        avc["ext"] = json!("mp4");
        let mut vp9_720 = format(720, "vp9", "none", "https://v.googlevideo.com/vp9720");
        vp9_720["tbr"] = json!(9999);
        let mut fast = format(1080, "vp9", "none", "https://v.googlevideo.com/vp91080p60");
        fast["fps"] = json!(60);
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(360,"vp9","none","https://v.googlevideo.com/360"),
            vp9_720,
            avc,
            format(1080,"vp9","none","https://v.googlevideo.com/vp91080"),
            fast,
            format(0,"none","opus","https://v.googlevideo.com/audio")
        ]}))
        .unwrap();
        let (tracks, audio, subtitles) = select_tracks(&info).unwrap();
        assert_eq!(audio.len(), 1);
        assert!(subtitles.is_empty());
        let labels: Vec<_> = tracks.iter().map(|track| track.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "1080p", "720p", "360p"]);
        assert_eq!(tracks[2].stream.url.path(), "/avc720");
        let (best, _) = select_streams(&info).unwrap();
        assert_eq!(best.url.path(), "/vp91080p60");
    }

    #[test]
    fn audio_tracks_dedupe_by_language_keep_original_first_and_normalize_labels() {
        let mut original = format(0, "none", "opus", "https://v.googlevideo.com/original");
        original["language"] = json!("en");
        original["language_preference"] = json!(10);
        original["format_note"] = json!("English (US) original (default), medium");
        original["abr"] = json!(64);
        let mut english_alt = format(0, "none", "opus", "https://v.googlevideo.com/english-alt");
        english_alt["language"] = json!("en");
        english_alt["language_preference"] = json!(-1);
        english_alt["format_note"] = json!("English - dubbed-auto, medium");
        english_alt["abr"] = json!(256);
        let mut hindi = format(0, "none", "opus", "https://v.googlevideo.com/hindi");
        hindi["language"] = json!("hi");
        hindi["language_preference"] = json!(-1);
        hindi["format_note"] = json!("Hindi, medium");
        hindi["abr"] = json!(128);
        let mut hindi_low = format(0, "none", "opus", "https://v.googlevideo.com/hindi-low");
        hindi_low["language"] = json!("hi");
        hindi_low["language_preference"] = json!(-1);
        hindi_low["format_note"] = json!("Hindi, low");
        hindi_low["abr"] = json!(48);
        let mut marathi = format(0, "none", "opus", "https://v.googlevideo.com/marathi");
        marathi["language"] = json!("mr");
        marathi["language_preference"] = json!(-1);
        marathi["format_note"] = json!("मराठी - dubbed-auto");
        marathi["abr"] = json!(96);
        let mut french = format(0, "none", "opus", "https://v.googlevideo.com/french");
        french["language"] = json!("fr");
        french["format_note"] = json!("Français - original (original)");
        let mut descriptive = format(0, "none", "opus", "https://v.googlevideo.com/descriptive");
        descriptive["language"] = json!("en");
        descriptive["language_preference"] = json!(-10);
        descriptive["format_note"] = json!("English (US) descriptive, medium");
        descriptive["abr"] = json!(999);
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080, "vp9", "none", "https://v.googlevideo.com/video"),
            hindi_low,
            hindi,
            marathi,
            french,
            descriptive,
            english_alt,
            original
        ]}))
        .unwrap();
        let (_, audio, _) = select_tracks(&info).unwrap();
        let labels: Vec<_> = audio.iter().map(|track| track.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "English (US) (Original)",
                "Français (Original)",
                "Hindi",
                "मराठी (auto-dubbed)"
            ]
        );
        assert_eq!(audio[0].stream.url.path(), "/original");
        assert_eq!(audio[1].stream.url.path(), "/french");
        assert_eq!(audio[2].stream.url.path(), "/hindi");
        assert_eq!(audio[3].stream.url.path(), "/marathi");
        let mut fallback = format(0, "none", "opus", "https://v.googlevideo.com/fallback");
        fallback["language"] = json!("de");
        fallback["language_preference"] = json!(10);
        fallback["format_note"] = json!("medium");
        let info: VideoInfo = serde_json::from_value(json!({
            "formats":[
                format(720, "vp9", "none", "https://v.googlevideo.com/video"),
                fallback
            ]
        }))
        .unwrap();
        let (_, audio, _) = select_tracks(&info).unwrap();
        assert_eq!(audio[0].label, "de (Original)");
    }

    #[test]
    fn manual_subtitles_are_filtered_deduped_and_sorted() {
        let info: VideoInfo = serde_json::from_value(json!({
            "formats":[format(720, "vp9", "opus", "https://v.googlevideo.com/x")],
            "automatic_captions": {
                "en": [{"ext":"vtt", "url":"https://www.youtube.com/auto.vtt", "name":"Auto"}]
            },
            "subtitles": {
                "hi": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=hi", "name":"Hindi"}],
                "en": [
                    {"ext":"srv3", "url":"https://www.youtube.com/api/timedtext?lang=en&fmt=srv3"},
                    {"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=en", "name":"   "},
                    {"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=en&later=1", "name":"Later"}
                ],
                "fr": [{"ext":"vtt", "url":"http://www.youtube.com/api/timedtext?lang=fr"}],
                "de": [{"ext":"vtt", "url":"https://user@www.youtube.com/api/timedtext?lang=de"}],
                "es": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=es", "name":"Spanish"}]
            }
        }))
        .unwrap();
        let (_, _, subtitles) = select_tracks(&info).unwrap();
        let entries: Vec<_> = subtitles
            .iter()
            .map(|subtitle| {
                (
                    subtitle.label.as_str(),
                    subtitle.srclang.as_str(),
                    subtitle.url.as_str(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("en", "en", "https://www.youtube.com/api/timedtext?lang=en"),
                (
                    "Hindi",
                    "hi",
                    "https://www.youtube.com/api/timedtext?lang=hi"
                ),
                (
                    "Spanish",
                    "es",
                    "https://www.youtube.com/api/timedtext?lang=es"
                ),
            ]
        );
    }

    #[test]
    fn automatic_captions_expose_original_and_translations() {
        let info: VideoInfo = serde_json::from_value(json!({
            "formats":[format(720, "vp9", "opus", "https://v.googlevideo.com/x")],
            "automatic_captions": {
                "ko-orig": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ko&kind=asr", "name":"Korean (Original)"}],
                "ko": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ko&kind=asr", "name":"Korean"}],
                "en": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ko&kind=asr&tlang=en", "name":"English"}],
                "de": [
                    {"ext":"srv3", "url":"https://www.youtube.com/api/timedtext?lang=ko&fmt=srv3"},
                    {"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ko&kind=asr&tlang=de", "name":"German"}
                ],
                "fr": [{"ext":"vtt", "url":"http://www.youtube.com/api/timedtext?lang=ko&tlang=fr"}],
                "es": [{"ext":"vtt", "url":"https://user@www.youtube.com/api/timedtext?lang=ko&tlang=es"}],
                "it": [{"ext":"srv3", "url":"https://www.youtube.com/api/timedtext?lang=ko&tlang=it&fmt=srv3"}]
            }
        }))
        .unwrap();
        let (_, _, subtitles) = select_tracks(&info).unwrap();
        let entries: Vec<_> = subtitles
            .iter()
            .map(|subtitle| {
                (
                    subtitle.label.as_str(),
                    subtitle.srclang.as_str(),
                    subtitle.url.as_str(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                (
                    "Korean (auto-generated)",
                    "ko",
                    "https://www.youtube.com/api/timedtext?lang=ko&kind=asr"
                ),
                (
                    "English (auto-translated)",
                    "en",
                    "https://www.youtube.com/api/timedtext?lang=ko&kind=asr&tlang=en"
                ),
                (
                    "German (auto-translated)",
                    "de",
                    "https://www.youtube.com/api/timedtext?lang=ko&kind=asr&tlang=de"
                ),
            ]
        );
        let info: VideoInfo = serde_json::from_value(json!({
            "formats":[format(720, "vp9", "opus", "https://v.googlevideo.com/x")],
            "subtitles": {
                "en": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=en", "name":"English"}]
            },
            "automatic_captions": {
                "ja-orig": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ja&kind=asr", "name":"Japanese (Original)"}],
                "en": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ja&kind=asr&tlang=en", "name":"English"}],
                "de": [{"ext":"vtt", "url":"https://www.youtube.com/api/timedtext?lang=ja&kind=asr&tlang=de", "name":"German"}]
            }
        }))
        .unwrap();
        let (_, _, subtitles) = select_tracks(&info).unwrap();
        let entries: Vec<_> = subtitles
            .iter()
            .map(|subtitle| {
                (
                    subtitle.label.as_str(),
                    subtitle.srclang.as_str(),
                    subtitle.url.as_str(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                (
                    "English",
                    "en",
                    "https://www.youtube.com/api/timedtext?lang=en"
                ),
                (
                    "Japanese (auto-generated)",
                    "ja",
                    "https://www.youtube.com/api/timedtext?lang=ja&kind=asr"
                ),
                (
                    "German (auto-translated)",
                    "de",
                    "https://www.youtube.com/api/timedtext?lang=ja&kind=asr&tlang=de"
                ),
            ]
        );
    }

    #[test]
    fn urls_manifests_live_and_unsupported_codecs_are_rejected() {
        for url in [
            "http://v.googlevideo.com/x",
            "https://googlevideo.com.evil.test/x",
            "https://evilgooglevideo.com/x",
            "https://user@v.googlevideo.com/x",
            "https://v.googlevideo.com:444/x",
            "file:///x",
            "https://127.0.0.1/x",
        ] {
            assert!(!allowed_url(&Url::parse(url).unwrap()));
        }
        assert!(allowed_url(
            &Url::parse("https://googlevideo.com/x").unwrap()
        ));
        for extra in [
            json!({"is_live":true}),
            json!({"live_status":"is_upcoming"}),
        ] {
            let mut data =
                json!({"formats":[format(1080,"vp9","opus","https://v.googlevideo.com/x")]});
            data.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(select_streams(&serde_json::from_value(data).unwrap()).is_err());
        }
        let mut item = format(1080, "vp9.2", "mp4a.40.2", "https://v.googlevideo.com/x");
        item["ext"] = json!("mp4");
        let info: VideoInfo = serde_json::from_value(json!({"formats":[item]})).unwrap();
        assert!(select_streams(&info).is_ok());
        for path in ["api/manifest/dash", "x.m3u8", "x.mpd"] {
            let item = format(
                1080,
                "vp9",
                "opus",
                &format!("https://v.googlevideo.com/{path}"),
            );
            let info = serde_json::from_value(json!({"formats":[item]})).unwrap();
            assert!(select_streams(&info).is_err());
        }
        for (field, value) in [
            ("protocol", json!("m3u8_native")),
            ("manifest_url", json!("https://v.googlevideo.com/m")),
            ("has_drm", json!(true)),
            ("vcodec", json!("av01.0")),
            ("acodec", json!("vorbis")),
            ("acodec", json!("mp4a.40.34")),
        ] {
            let mut item = format(1080, "vp9", "opus", "https://v.googlevideo.com/x");
            item[field] = value;
            let info = serde_json::from_value(json!({"formats":[item]})).unwrap();
            assert!(select_streams(&info).is_err());
        }
    }

    #[test]
    fn cookies_obey_domain_path_secure_and_expiry() {
        let jar = Jar::default();
        load_cookies(&jar, b"# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/media\tTRUE\t0\tsecure\tsynthetic\n\
            v.googlevideo.com\tFALSE\t/\tFALSE\t0\thost\tonly\n\
            .googlevideo.com\tTRUE\t/\tFALSE\t1\texpired\tnever\n").unwrap();
        let cookies = |url: &str| {
            jar.cookies(&Url::parse(url).unwrap())
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default()
        };
        let value = cookies("https://v.googlevideo.com/media/x");
        assert!(value.contains("secure=synthetic") && value.contains("host=only"));
        assert!(!value.contains("expired"));
        assert!(!cookies("http://v.googlevideo.com/media/x").contains("secure"));
        assert!(!cookies("https://v.googlevideo.com/else").contains("secure"));
        assert!(!cookies("https://s.v.googlevideo.com/media/x").contains("host"));
        assert!(cookies("https://evilgooglevideo.com/media/x").is_empty());
        for bytes in [
            b"not a netscape file".as_slice(),
            b"# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tx\tbad\rinjection\n",
        ] {
            assert!(parse_cookies(bytes).is_err());
        }
    }

    #[test]
    fn quoted_netscape_values_survive_and_unrelated_cookies_stay_out() {
        let bytes = b"# Netscape HTTP Cookie File\n.example.com\tTRUE\t/\tTRUE\t0\tpreference\t\"dark\"\n.youtube.com\tTRUE\t/\tTRUE\t0\tsession\t\"youtube\"\n.example.com\tTRUE\t/\tTRUE\t0\tother\ta;b,c\\d\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tpreference\t\"dark\"\n";
        let parsed = parse_cookies(bytes).unwrap();
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].value, "\"dark\"");
        assert_eq!(parsed[1].value, "\"youtube\"");
        let jar = Jar::default();
        load_cookies(&jar, bytes).unwrap();
        let value = jar
            .cookies(&Url::parse("https://v.googlevideo.com/").unwrap())
            .unwrap();
        assert_eq!(value.to_str().unwrap(), "preference=\"dark\"");
        for host in ["example.com", "youtube.com"] {
            assert!(jar
                .cookies(&Url::parse(&format!("https://{host}/")).unwrap())
                .is_none());
        }
        for value in [
            "bad; Domain=example.com",
            "\"bad; Path=/\"",
            "\"unterminated",
            "bad\rvalue",
            "bad\0value",
            "bad\nvalue",
        ] {
            let bytes = format!(
                "# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tx\t{value}\n"
            );
            assert!(
                load_cookies(&Jar::default(), bytes.as_bytes()).is_err(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn errors_are_sanitized_and_browser_mapping_is_explicit() {
        let error = text::playback(&PlaybackError::Extraction(ExtractionError::Failed(
            extraction_failure(
                b"ERROR cookie signed=https://v.googlevideo.com/?secret=synthetic",
                true,
            ),
        )));
        assert!(!error.contains("synthetic") && !error.contains("https://"));
        fn assert_send<T: Send>() {}
        assert_send::<Media>();
        assert_eq!(CookieSource::default(), CookieSource::DefaultBrowser);
    }

    #[test]
    fn authentication_advice_is_not_misreported_as_a_cookie_database_error() {
        let auth = text::playback(&PlaybackError::Extraction(ExtractionError::Failed(
            extraction_failure(
                b"ERROR: Sign in to confirm you're not a bot. Use --cookies-from-browser or --cookies for authentication.",
                true,
            ),
        )));
        assert!(auth.contains("eligible signed-in account"));
        for message in [
            "Could not copy Chrome cookie database",
            "sqlite3: database is locked",
            "Failed to decrypt with DPAPI",
            "Permission denied: browser/Cookies",
            "Could not find Firefox cookies database in selected profile",
        ] {
            let error = text::playback(&PlaybackError::Extraction(ExtractionError::Failed(
                extraction_failure(message.as_bytes(), true),
            )));
            assert!(error.starts_with("Cannot read the saved YouTube session"));
            assert!(error.contains("sign in to YouTube from YouTube cookies in Settings"));
        }
        let other = |stderr: &[u8]| {
            text::playback(&PlaybackError::Extraction(ExtractionError::Failed(
                extraction_failure(stderr, true),
            )))
        };
        assert!(other(b"ERROR: cookie advice only").starts_with("Cannot resolve playback"));
        assert!(other(b"No supported JavaScript runtime could be found")
            .contains("supported JavaScript runtime"));
        assert!(other(b"n challenge solving failed").contains("playback challenge"));
    }

    #[test]
    fn named_browsers_keep_their_cookie_args_and_in_app_sources_add_none() {
        for (source, browser) in [
            (CookieSource::Chrome, "chrome"),
            (CookieSource::Edge, "edge"),
            (CookieSource::Brave, "brave"),
            (CookieSource::Firefox, "firefox"),
        ] {
            let mut command = Command::new("synthetic-yt-dlp");
            command.args(browser_cookie_args(&source));
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["--cookies-from-browser", browser]
            );
        }
        for source in [
            CookieSource::DefaultBrowser,
            CookieSource::ConnectedBrowser,
            CookieSource::File(PathBuf::new()),
            CookieSource::None,
        ] {
            assert!(browser_cookie_args(&source).is_empty());
        }
        #[cfg(windows)]
        {
            let error = text::playback(&PlaybackError::Cookies(
                CookieSourceError::SessionUnavailable,
            ));
            assert!(error.starts_with("Not signed in to YouTube"));
        }
    }

    #[test]
    fn combined_only_cookie_extraction_retries_without_cookies() {
        let tracks = |audio: bool| TrackSet {
            videos: vec![VideoTrack {
                stream: Stream {
                    url: Url::parse("https://v.googlevideo.com/synthetic").unwrap(),
                    headers: HeaderMap::new(),
                },
                label: "360p".to_owned(),
                width: 640,
                height: 360,
            }],
            audio: audio
                .then(|| AudioTrack {
                    stream: Stream {
                        url: Url::parse("https://v.googlevideo.com/audio").unwrap(),
                        headers: HeaderMap::new(),
                    },
                    label: "English (Original)".to_owned(),
                })
                .into_iter()
                .collect(),
            subtitles: Vec::new(),
        };
        assert!(needs_cookie_free_retry(
            &CookieSource::ConnectedBrowser,
            &tracks(false)
        ));
        assert!(needs_cookie_free_retry(
            &CookieSource::Chrome,
            &tracks(false)
        ));
        assert!(!needs_cookie_free_retry(
            &CookieSource::None,
            &tracks(false)
        ));
        assert!(!needs_cookie_free_retry(
            &CookieSource::ConnectedBrowser,
            &tracks(true)
        ));
    }

    #[test]
    fn default_quality_matches_native_monitor_or_next_below() {
        let track = |width, height| VideoTrack {
            stream: Stream {
                url: Url::parse("https://v.googlevideo.com/synthetic").unwrap(),
                headers: HeaderMap::new(),
            },
            label: format!("{height}p"),
            width,
            height,
        };
        let tracks = vec![
            track(3840, 2160),
            track(2560, 1440),
            track(1920, 1080),
            track(1280, 720),
        ];
        assert_eq!(
            default_quality_index(&tracks, Some((1920, 1080))),
            2,
            "exact native"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((2560, 1440))),
            1,
            "exact native 1440p"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((1366, 768))),
            3,
            "highest below native"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((800, 600))),
            3,
            "all above native: lowest available"
        );
        assert_eq!(default_quality_index(&tracks, None), 0, "unknown monitor");
        assert_eq!(
            default_quality_index(&tracks, Some((0, 0))),
            0,
            "degenerate monitor"
        );
        let portrait = vec![track(2160, 3840), track(720, 1280)];
        assert_eq!(default_quality_index(&portrait, Some((1920, 1080))), 1);
        let unknown_first = vec![track(0, 0), track(1920, 1080)];
        assert_eq!(default_quality_index(&unknown_first, Some((1920, 1080))), 1);
        assert_eq!(default_quality_index(&unknown_first, None), 0);
    }

    #[test]
    fn stream_headers_only_allow_safe_request_metadata() {
        let info: VideoInfo = serde_json::from_value(json!({"http_headers":{
            "Cookie":"secret=synthetic", "Authorization":"Bearer synthetic", "Host":"evil.test",
            "Range":"bytes=1-2", "User-Agent":"synthetic-player", "Referer":"https://www.youtube.com/"
        }, "formats":[format(1080,"vp9","opus","https://v.googlevideo.com/x")]})).unwrap();
        let (stream, _) = select_streams(&info).unwrap();
        assert_eq!(stream.headers["user-agent"], "synthetic-player");
        assert_eq!(stream.headers["referer"], "https://www.youtube.com/");
        for name in ["cookie", "authorization", "host", "range"] {
            assert!(!stream.headers.contains_key(name));
        }
    }

    #[test]
    #[ignore = "synthetic subprocess fixture"]
    fn process_fixture() {
        let Ok(mode) = std::env::var("FEEDLESS_STREAM_TEST_HELPER") else {
            return;
        };
        match mode.as_str() {
            "output" => {
                io::stdout().write_all(&vec![b'A'; 32768]).unwrap();
                io::stderr().write_all(&vec![b'B'; 32768]).unwrap();
            }
            "large" => io::stdout().write_all(&vec![b'A'; 262144]).unwrap(),
            "sleep" => thread::sleep(Duration::from_secs(30)),
            _ => panic!("unknown synthetic helper mode"),
        }
        std::process::exit(0);
    }

    #[test]
    fn helpers_drain_both_pipes_and_obey_limits_deadlines_and_cancellation() {
        let command = |mode: &str| {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--ignored",
                    "--exact",
                    "playback::stream::tests::process_fixture",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("FEEDLESS_STREAM_TEST_HELPER", mode);
            command
        };
        let output = capture(
            &mut command("output"),
            &AtomicBool::new(false),
            Duration::from_secs(5),
            ERROR_LIMIT,
            ERROR_LIMIT,
        )
        .unwrap();
        assert!(output.success);
        assert!(output
            .stdout
            .windows(32768)
            .any(|bytes| bytes.iter().all(|b| *b == b'A')));
        assert_eq!(output.stderr, vec![b'B'; 32768]);
        assert!(capture(
            &mut command("large"),
            &AtomicBool::new(false),
            Duration::from_secs(5),
            1024,
            1024
        )
        .is_err());
        let start = Instant::now();
        assert!(capture(
            &mut command("sleep"),
            &AtomicBool::new(false),
            Duration::from_millis(100),
            1024,
            1024
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::Release);
        });
        let start = Instant::now();
        let error = capture(
            &mut command("sleep"),
            &cancel,
            Duration::from_secs(5),
            1024,
            1024,
        )
        .err()
        .unwrap();
        trigger.join().unwrap();
        assert!(text::command(&error).contains("cancelled"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn bounded_drains_and_private_directory_cleanup() {
        let overflow = Arc::new(AtomicBool::new(false));
        assert!(drain(Cursor::new(vec![0; 50]), 49, overflow.clone()).is_err());
        assert!(overflow.load(Ordering::Acquire));
        assert_eq!(
            drain(
                Cursor::new(vec![0; 50]),
                50,
                Arc::new(AtomicBool::new(false))
            )
            .unwrap()
            .len(),
            50
        );
        let directory = PrivateDirectory::new(&AtomicBool::new(false)).unwrap();
        let path = directory.0.clone();
        fs::write(path.join("synthetic"), b"synthetic").unwrap();
        drop(directory);
        assert!(!path.exists());
    }
}
