mod cookies;
mod extract;
mod proxy;
mod tracks;

use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{anyhow, bail, Result};
use reqwest::{cookie::Jar, redirect::Policy, Client};

use crate::platform::logging;
// cookie names and the `proxy` request header names share the token grammar
use crate::cookies::netscape::header_token;
use crate::data::preferences::CookieSource;

#[cfg(windows)]
pub(crate) use cookies::default_browser_source;
#[cfg(windows)]
use cookies::{connector_cookies, live_connector_cookies};
use cookies::{
    cookie_source_label, default_browser, load_cookies, parse_cookies, read_cookie_file,
    PrivateDirectory,
};
use extract::{extract_video_info, VideoInfo};
#[cfg(windows)]
pub(crate) use extract::{run_system_command, run_system_command_captured, system_command};
use proxy::Server;
use tracks::{allowed_url, select_tracks, Stream, VideoTrack};

const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
const ERROR_LIMIT: usize = 64 * 1024;
const HEADER_LIMIT: usize = 16 * 1024;
const WORKERS: usize = 4;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);
const FORBIDDEN_RETRY_DELAY: Duration = Duration::from_secs(6);

pub(crate) struct Media {
    pub page_url: String,
    pub subscriber_count: Option<u64>,
    pub remembered_session: bool,
    server: Server,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.server.shutdown();
    }
}

pub(crate) struct PlaybackOptions {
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
) -> Result<Media> {
    crate::data::model::validate_video_id(id)?;
    check_cancel(&cancel)?;
    let source = resolve_source(source, &cancel)?;
    logging::debug(format!(
        "resolving video {id} with {}",
        cookie_source_label(&source)
    ));
    let mut plan = CookiePlan::create(source, &cancel)?;
    logging::debug("extracting video metadata with yt-dlp");
    let info = extract_info(id, &mut plan, &cancel)?;
    let tracks = select_playback_tracks(&info)?;
    #[cfg(windows)]
    plan.store_fresh_session(&cancel);
    serve(
        plan,
        info,
        tracks,
        start_seconds,
        background,
        options,
        cancel,
    )
}

/// `DefaultBrowser` resolves to its concrete browser; every other source is
/// already explicit.
fn resolve_source(source: &CookieSource, cancel: &AtomicBool) -> Result<CookieSource> {
    match source {
        CookieSource::DefaultBrowser => default_browser(cancel),
        other => Ok(other.clone()),
    }
}

/// private playback cookies for one resolve: the effective source, the private
/// directory holding the `cookies.txt` written before extraction, and whether
/// those bytes came from the remembered browser session.
struct CookiePlan {
    source: CookieSource,
    directory: Option<PrivateDirectory>,
    jar_path: Option<PathBuf>,
    remembered_session: bool,
    /// live connector snapshot, stored only after extraction succeeds
    #[cfg(windows)]
    fresh_connector_cookies: Option<Vec<u8>>,
}

impl CookiePlan {
    /// create the private directory and write its cookie file before extraction,
    /// preferring the remembered session wherever the source allows it.
    fn create(source: CookieSource, cancel: &AtomicBool) -> Result<Self> {
        let directory = if source == CookieSource::None {
            None
        } else {
            Some(PrivateDirectory::new(cancel)?)
        };
        let jar_path = directory.as_ref().map(|dir| dir.0.join("cookies.txt"));
        #[cfg(windows)]
        let mut fresh_connector_cookies = None;
        let mut remembered_session = false;
        if let Some(path) = &jar_path {
            let bytes = match &source {
                CookieSource::File(original) => {
                    let bytes = read_cookie_file(original)?;
                    parse_cookies(&bytes)?;
                    bytes
                }
                #[cfg(windows)]
                source if source.uses_connector() => {
                    let (bytes, used_cached) =
                        connector_cookies(cancel, &mut fresh_connector_cookies)?;
                    remembered_session = used_cached;
                    bytes
                }
                #[cfg(not(windows))]
                CookieSource::ConnectedBrowser => {
                    bail!("Connected browser cookies are available on Windows; select a browser or file in Cookies settings")
                }
                _ => b"# Netscape HTTP Cookie File\n".to_vec(),
            };
            write_cookie_file(path, &bytes, CookieFileWrite::Create)?;
        }
        Ok(Self {
            source,
            directory,
            jar_path,
            remembered_session,
            #[cfg(windows)]
            fresh_connector_cookies,
        })
    }

    fn directory_path(&self) -> Option<&Path> {
        self.directory.as_ref().map(|dir| dir.0.as_path())
    }

    /// replace the private cookie file with a live connector snapshot after the
    /// remembered session failed extraction; the snapshot is recorded on the
    /// plan, so only a successful retry lets the store step persist it.
    #[cfg(windows)]
    fn replace_with_live_session(&mut self, cancel: &AtomicBool) -> Result<()> {
        let live = live_connector_cookies(cancel, &mut self.fresh_connector_cookies)
            .map_err(|failure| anyhow!(failure.message()))?;
        if let Some(path) = &self.jar_path {
            write_cookie_file(path, &live, CookieFileWrite::Replace)?;
        }
        Ok(())
    }

    /// persist the connector snapshot taken during extraction as the remembered
    /// session.
    #[cfg(windows)]
    fn store_fresh_session(&self, cancel: &AtomicBool) {
        if let Some(bytes) = &self.fresh_connector_cookies {
            if crate::cookies::cache::store(bytes, cancel).is_ok() {
                logging::debug("stored the remembered browser session");
            }
        }
    }
}

enum CookieFileWrite {
    /// the plan's first write into a fresh private directory
    Create,
    /// the live-snapshot retry replacing that file
    #[cfg_attr(not(windows), allow(dead_code))]
    Replace,
}

fn write_cookie_file(path: &Path, bytes: &[u8], mode: CookieFileWrite) -> Result<()> {
    let mut file = match mode {
        CookieFileWrite::Create => OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| anyhow!("Cannot create the private playback cookie file"))?,
        CookieFileWrite::Replace => OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(path)
            .map_err(|_| anyhow!("Cannot write the private playback cookie file"))?,
    };
    file.write_all(bytes)
        .map_err(|_| anyhow!("Cannot write the private playback cookie file"))
}

fn extract_once(id: &str, plan: &CookiePlan, cancel: &AtomicBool) -> Result<VideoInfo> {
    extract_video_info(
        id,
        &plan.source,
        plan.jar_path.as_deref(),
        plan.directory_path(),
        cancel,
    )
}

/// extract once; without the connector there is no remembered session to retry.
#[cfg(not(windows))]
fn extract_info(id: &str, plan: &mut CookiePlan, cancel: &AtomicBool) -> Result<VideoInfo> {
    extract_once(id, plan, cancel)
}

/// extract once, and retry once with a live connector snapshot when the
/// remembered session fails extraction.
#[cfg(windows)]
fn extract_info(id: &str, plan: &mut CookiePlan, cancel: &AtomicBool) -> Result<VideoInfo> {
    let info = extract_once(id, plan, cancel);
    if info.is_ok() || !plan.remembered_session {
        return info;
    }
    // The remembered session did not pass extraction; retry once with a
    // fresh live snapshot instead of failing playback outright.
    logging::debug(
        "remembered browser session failed extraction; retrying with a live connector snapshot",
    );
    plan.replace_with_live_session(cancel)?;
    let retried = extract_once(id, plan, cancel);
    if retried.is_ok() {
        plan.remembered_session = false;
    }
    retried
}

/// the proxy's playable selection from one extraction.
struct TrackSet {
    videos: Vec<VideoTrack>,
    audio: Option<Stream>,
}

fn select_playback_tracks(info: &VideoInfo) -> Result<TrackSet> {
    let (videos, audio) = select_tracks(info)?;
    logging::debug(format!(
        "selected {} video track(s) and {} audio stream(s)",
        videos.len(),
        usize::from(audio.is_some())
    ));
    Ok(TrackSet { videos, audio })
}

/// load the private jar, start the proxy, and build the page handle.
fn serve(
    plan: CookiePlan,
    info: VideoInfo,
    tracks: TrackSet,
    start_seconds: u64,
    background: (u8, u8, u8),
    options: PlaybackOptions,
    cancel: Arc<AtomicBool>,
) -> Result<Media> {
    let CookiePlan {
        directory,
        jar_path,
        remembered_session,
        ..
    } = plan;
    let jar = Arc::new(Jar::default());
    if let Some(path) = &jar_path {
        load_cookies(&jar, &read_cookie_file(path)?)?;
    }
    drop(directory);
    let client = playback_http_client(jar)?;
    let background = format!(
        "#{:02x}{:02x}{:02x}",
        background.0, background.1, background.2
    );
    let server = Server::new(
        client,
        tracks.videos,
        tracks.audio,
        start_seconds,
        background,
        PlaybackOptions {
            volume_percent: options.volume_percent.min(100),
            monitor: options.monitor,
        },
        cancel,
    )?;
    Ok(Media {
        page_url: format!("http://{}/{}/", server.state.host, server.state.token),
        subscriber_count: info.channel_follower_count,
        remembered_session,
        server,
    })
}

/// async playback client: HTTPS-only, no proxy, bounded connect/read (no total
/// timeout), the private cookie jar, and a media-URL redirect policy. stays in
/// `stream` because the policy is `tracks::allowed_url`; net.rs owns the
/// blocking presets only.
fn playback_http_client(jar: Arc<Jar>) -> Result<Client> {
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
        .map_err(|_| anyhow!("Cannot initialize secure playback networking"))
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        bail!("Playback cancelled");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::cookies::*;
    use super::extract::*;
    use super::proxy::*;
    use super::tracks::*;
    use super::*;
    use crate::data::preferences::CookieSource;
    use reqwest::cookie::CookieStore;
    use reqwest::header::{HeaderMap, HeaderValue};
    use serde_json::json;
    use std::{
        fs,
        io::{self, Cursor, Read},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        process::Command,
        thread,
        time::Instant,
    };
    use tiny_http::{HTTPVersion, Response, StatusCode};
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
        assert_eq!(audio.unwrap().url.path(), "/audio");
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080,"vp9","none","https://v.googlevideo.com/silent"),
            format(720,"vp9","opus","https://v.googlevideo.com/combined")
        ]}))
        .unwrap();
        let (video, audio) = select_streams(&info).unwrap();
        assert_eq!(video.url.path(), "/combined");
        assert!(audio.is_none());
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
        let (tracks, audio) = select_tracks(&info).unwrap();
        assert!(audio.is_some());
        let labels: Vec<_> = tracks.iter().map(|track| track.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "1080p", "720p", "360p"]);
        // duplicate 720p collapses to the preferred AVC/mp4 format, even
        // against a much higher-bitrate VP9 track.
        assert_eq!(tracks[2].stream.url.path(), "/avc720");
        let (best, _) = select_streams(&info).unwrap();
        assert_eq!(best.url.path(), "/vp91080p60");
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
    fn ranges_and_request_framing_are_strict() {
        for valid in ["bytes=0-", "bytes=0-0", "bytes=-20", "bytes=5-100"] {
            assert!(valid_range(valid));
        }
        for invalid in [
            "bytes=-",
            "bytes=-0",
            "bytes=10-1",
            "bytes=0-1,2-3",
            "bytes=+1-2",
            "bytes=0-18446744073709551616",
            "bytes=0-\r\nHost:x",
        ] {
            assert!(!valid_range(invalid));
        }
        let host = "127.0.0.1:2345";
        let request = parse_request(
            b"HEAD /token/video HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nRange: bytes=5-\r\n\r\n",
            host,
        )
        .unwrap();
        assert!(request.head);
        assert_eq!(request.range.as_deref(), Some("bytes=5-"));
        for bad in [
            "GET / HTTP/1.0\r\nHost: 127.0.0.1:2345\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nHost: 127.0.0.1:2345\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nTransfer-Encoding: chunked\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nContent-Length: 5\r\n\r\n",
        ] {
            assert!(parse_request(bad.as_bytes(), host).is_err());
        }
    }

    #[test]
    fn upstream_ranges_preserve_status_headers_and_reject_ambiguous_framing() {
        let mut headers = HeaderMap::new();
        headers.insert("content-length", HeaderValue::from_static("10"));
        headers.insert("content-range", HeaderValue::from_static("bytes 5-14/100"));
        headers.insert("content-type", HeaderValue::from_static("video/webm"));
        headers.insert("set-cookie", HeaderValue::from_static("secret=synthetic"));
        headers.append("set-cookie", HeaderValue::from_static("second=synthetic"));
        headers.insert(
            "location",
            HeaderValue::from_static("https://v.googlevideo.com/signed"),
        );
        let (safe, length) = upstream_headers(206, &headers).unwrap();
        let wire = |status, head, headers, body: &'static [u8], length| {
            let mut output = Vec::new();
            Response::new(StatusCode(status), headers, Cursor::new(body), length, None)
                .with_chunked_threshold(usize::MAX)
                .raw_print(&mut output, HTTPVersion(1, 1), &[], head, None)
                .unwrap();
            String::from_utf8(output).unwrap()
        };
        let output = wire(206, false, safe.clone(), b"0123456789", length);
        assert!(output.starts_with("HTTP/1.1 206"));
        assert!(output
            .to_ascii_lowercase()
            .contains("content-length: 10\r\n"));
        assert!(output.ends_with("0123456789"));
        let output = wire(206, true, safe.clone(), b"0123456789", length);
        assert!(output.ends_with("\r\n\r\n"));
        assert_eq!(length, Some(10));
        assert!(safe
            .iter()
            .any(|h| h.field.equiv("content-range") && h.value.as_str() == "bytes 5-14/100"));
        assert!(!safe
            .iter()
            .any(|h| h.field.equiv("set-cookie") || h.field.equiv("location")));
        assert!(upstream_headers(200, &headers).is_none());
        headers.insert("content-length", HeaderValue::from_static("11"));
        assert!(upstream_headers(206, &headers).is_none());
        headers.remove("content-length");
        assert!(upstream_headers(206, &headers).is_none());
        headers.insert("transfer-encoding", HeaderValue::from_static("chunked"));
        assert!(upstream_headers(206, &headers).is_some());
        headers.insert("content-range", HeaderValue::from_static("bytes */100"));
        let (safe, _) = upstream_headers(416, &headers).unwrap();
        let output = wire(416, false, safe, b"", Some(0));
        assert!(output.starts_with("HTTP/1.1 416"));
        assert!(output
            .to_ascii_lowercase()
            .contains("content-range: bytes */100\r\n"));
    }

    #[test]
    fn errors_are_sanitized_and_browser_mapping_is_explicit() {
        let error = extraction_error(
            b"ERROR cookie signed=https://v.googlevideo.com/?secret=synthetic",
            true,
        );
        assert!(!error.contains("synthetic") && !error.contains("https://"));
        assert_eq!(browser_progid("ChromeHTML").unwrap(), CookieSource::Chrome);
        assert_eq!(browser_progid("MSEdgeHTM").unwrap(), CookieSource::Edge);
        assert_eq!(
            browser_progid("FirefoxURL-1234").unwrap(),
            CookieSource::Firefox
        );
        assert_eq!(browser_progid("BraveHTML").unwrap(), CookieSource::Brave);
        assert!(browser_progid("OtherHTML").is_err());
        fn assert_send<T: Send>() {}
        assert_send::<Media>();
        assert_eq!(CookieSource::default(), CookieSource::DefaultBrowser);
    }

    #[test]
    fn authentication_advice_is_not_misreported_as_a_cookie_database_error() {
        let auth = extraction_error(
            b"ERROR: Sign in to confirm you're not a bot. Use --cookies-from-browser or --cookies for authentication.",
            true,
        );
        assert!(auth.contains("eligible signed-in account"));
        for message in [
            "Could not copy Chrome cookie database",
            "sqlite3: database is locked",
            "Failed to decrypt with DPAPI",
            "Permission denied: browser/Cookies",
            "Could not find Firefox cookies database in selected profile",
        ] {
            let error = extraction_error(message.as_bytes(), true);
            assert!(error.starts_with("Cannot read the selected browser cookies"));
            assert!(error.contains("choose Connected browser"));
        }
        assert!(extraction_error(b"ERROR: cookie advice only", true)
            .starts_with("Cannot resolve playback"));
        assert!(
            extraction_error(b"No supported JavaScript runtime could be found", true)
                .contains("supported JavaScript runtime")
        );
        assert!(
            extraction_error(b"n challenge solving failed", true).contains("playback challenge")
        );
    }

    #[test]
    fn named_and_default_browsers_keep_their_cookie_sources() {
        for (progid, source, browser) in [
            ("ChromeHTML", CookieSource::Chrome, "chrome"),
            ("MSEdgeHTM", CookieSource::Edge, "edge"),
            ("BraveHTML", CookieSource::Brave, "brave"),
            ("FirefoxURL-1234", CookieSource::Firefox, "firefox"),
        ] {
            let resolved_default = browser_progid(progid).unwrap();
            assert_eq!(resolved_default, source);
            for selected in [&source, &resolved_default] {
                let mut command = Command::new("synthetic-yt-dlp");
                command.args(browser_cookie_args(selected));
                assert_eq!(
                    command.get_args().collect::<Vec<_>>(),
                    ["--cookies-from-browser", browser]
                );
                #[cfg(windows)]
                assert!(!selected.uses_connector());
            }
        }
        for source in [
            CookieSource::ConnectedBrowser,
            CookieSource::File(PathBuf::new()),
            CookieSource::None,
        ] {
            assert!(browser_cookie_args(&source).is_empty());
        }
        #[cfg(windows)]
        {
            assert!(!CookieSource::default().uses_connector());
            assert!(CookieSource::ConnectedBrowser.uses_connector());
            for source in [
                CookieSource::DefaultBrowser,
                CookieSource::Chrome,
                CookieSource::Edge,
                CookieSource::Firefox,
                CookieSource::Brave,
                CookieSource::File(PathBuf::new()),
                CookieSource::None,
            ] {
                assert!(!source.uses_connector());
            }
        }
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
        // portrait track: short side is the width.
        let portrait = vec![track(2160, 3840), track(720, 1280)];
        assert_eq!(default_quality_index(&portrait, Some((1920, 1080))), 1);
        // unknown dimensions never win over a known fit at or below native.
        let unknown_first = vec![track(0, 0), track(1920, 1080)];
        assert_eq!(default_quality_index(&unknown_first, Some((1920, 1080))), 1);
        assert_eq!(default_quality_index(&unknown_first, None), 0);
    }

    fn test_server() -> Server {
        let stream = Stream {
            url: Url::parse("https://v.googlevideo.com/synthetic").unwrap(),
            headers: HeaderMap::new(),
        };
        Server::new(
            Client::builder().no_proxy().build().unwrap(),
            vec![VideoTrack {
                stream,
                label: "1080p".to_owned(),
                width: 1920,
                height: 1080,
            }],
            None,
            42,
            "#102030".to_owned(),
            PlaybackOptions {
                volume_percent: 100,
                monitor: None,
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
    }

    fn request(server: &Server, path: &str, method: &str) -> String {
        let mut socket = TcpStream::connect(&server.state.host).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        write!(
            socket,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n\r\n",
            server.state.host
        )
        .unwrap();
        let mut output = String::new();
        socket.read_to_string(&mut output).unwrap();
        output
    }

    #[test]
    fn server_routes_head_and_cancellation_are_bounded() {
        let server = test_server();
        let base = format!("/{}/", server.state.token);
        let response = request(&server, &format!("{base}media.json"), "GET");
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with(
            "{\"audio\":false,\"background\":\"#102030\",\"defaultQuality\":0,\"qualities\":[{\"label\":\"1080p\",\"source\":\"video\"}],\"startSeconds\":42,\"volume\":1.0}"
        ));
        let response = request(&server, &base, "HEAD");
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with("\r\n\r\n"));
        for path in [
            "/".to_owned(),
            format!("{base}audio"),
            format!("{base}video?url=https://evil.test"),
        ] {
            assert!(request(&server, &path, "GET").starts_with("HTTP/1.1 404"));
        }
        let mut sockets = Vec::new();
        for _ in 0..WORKERS {
            let mut socket = TcpStream::connect(&server.state.host).unwrap();
            socket.write_all(b"GET /").unwrap();
            sockets.push(socket);
        }
        let started = Instant::now();
        server.state.cancel.store(true, Ordering::Release);
        drop(server);
        assert!(started.elapsed() < Duration::from_secs(2));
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
    fn incremental_reads_and_copy_cancellation_do_not_buffer_or_retry_forever() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut buffer = [0; 4096];
            let _ = socket.read(&mut buffer).unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nContent-Type: video/webm\r\n\r\nfirst").unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(2));
        });
        let server = test_server();
        let response = server
            .state
            .runtime
            .block_on(async {
                server
                    .state
                    .client
                    .get(format!("http://{address}/synthetic"))
                    .send()
                    .await
            })
            .unwrap();
        let mut reader = CancelReader {
            response,
            state: &server.state,
            remaining: Some(1000000),
            chunk: Cursor::new(Vec::new()),
        };
        let mut buffer = [0; 5];
        reader.read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"first");
        server.state.cancel.store(true, Ordering::Release);
        assert_eq!(
            io::copy(&mut reader, &mut io::sink()).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        release.send(()).unwrap();
        upstream.join().unwrap();
    }

    #[test]
    fn idle_timeout_allows_long_transfers_but_rejects_stalled_reads() {
        let idle = Duration::from_millis(200);
        for stalled in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let upstream = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(socket.read(&mut request).unwrap() > 0);
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: video/webm\r\n\r\n0").unwrap();
                if stalled {
                    thread::sleep(idle * 2);
                } else {
                    for byte in b"1234567" {
                        thread::sleep(Duration::from_millis(60));
                        socket.write_all(&[*byte]).unwrap();
                    }
                }
            });
            let server = test_server();
            let client = Client::builder()
                .no_proxy()
                .connect_timeout(idle)
                .read_timeout(idle)
                .build()
                .unwrap();
            let response = server
                .state
                .runtime
                .block_on(async { client.get(format!("http://{address}/")).send().await })
                .unwrap();
            let mut reader = CancelReader {
                response,
                state: &server.state,
                remaining: Some(8),
                chunk: Cursor::new(Vec::new()),
            };
            let start = Instant::now();
            let mut body = Vec::new();
            let result = reader.read_to_end(&mut body);
            if stalled {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
                assert!(start.elapsed() < idle * 3);
                assert_eq!(body, b"0");
            } else {
                result.unwrap();
                assert_eq!(body, b"01234567");
                assert!(start.elapsed() > idle);
            }
            upstream.join().unwrap();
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
        assert!(error.to_string().contains("cancelled"));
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

    #[test]
    fn proxy_drops_upstream_responses_without_killing_workers() {
        // The proxy rejects non-Googlevideo upstreams after receiving headers and
        // drops that response on a worker thread. Repeat past WORKERS so a worker
        // killed by a drop outside the Tokio runtime cannot hide behind the pool.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = thread::spawn(move || {
            for _ in 0..8 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buffer = [0; 4096];
                let _ = socket.read(&mut buffer);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nContent-Type: video/webm\r\n\r\nfirst",
                    )
                    .unwrap();
                // Hold the connection open with an unread body: dropping the
                // proxied response must actively close it.
                let mut extra = [0; 1024];
                let _ = socket.read(&mut extra);
            }
        });
        let stream = Stream {
            url: Url::parse(&format!("http://{address}/synthetic")).unwrap(),
            headers: HeaderMap::new(),
        };
        let server = Server::new(
            Client::builder().no_proxy().build().unwrap(),
            vec![VideoTrack {
                stream,
                label: "1080p".to_owned(),
                width: 1920,
                height: 1080,
            }],
            None,
            0,
            "#000000".to_owned(),
            PlaybackOptions {
                volume_percent: 100,
                monitor: None,
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let base = format!("/{}/", server.state.token);
        for _ in 0..8 {
            let response = request(&server, &format!("{base}video"), "GET");
            assert!(response.starts_with("HTTP/1.1 502"), "{response}");
        }
        let started = Instant::now();
        drop(server);
        assert!(started.elapsed() < Duration::from_secs(2));
        upstream.join().unwrap();
    }
}
