use anyhow::{anyhow, bail, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use url::Url;

use super::extract::{Format, VideoInfo};

#[derive(Clone)]
pub(super) struct Stream {
    pub(super) url: Url,
    pub(super) headers: HeaderMap,
}

pub(super) struct VideoTrack {
    pub(super) stream: Stream,
    pub(super) label: String,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// Highest track at or below the monitor's native short side (tracks are
/// best-first, so the first fit wins); if every track exceeds it, the lowest
/// track. Unknown dimensions and unknown monitors fall back to the best track.
pub(super) fn default_quality_index(tracks: &[VideoTrack], monitor: Option<(u32, u32)>) -> usize {
    let Some((width, height)) = monitor.filter(|&(width, height)| width > 0 && height > 0) else {
        return 0;
    };
    let native = width.min(height);
    let short_side = |track: &VideoTrack| {
        if track.width > 0 && track.height > 0 {
            track.width.min(track.height)
        } else {
            track.height
        }
    };
    let mut lowest_known = None;
    for (index, track) in tracks.iter().enumerate() {
        let short_side = short_side(track);
        if short_side == 0 {
            continue;
        }
        lowest_known = Some(index);
        if short_side <= native {
            return index;
        }
    }
    lowest_known.unwrap_or(0)
}

pub(super) fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.fragment().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "googlevideo.com" || host.ends_with(".googlevideo.com"))
}

fn direct(format: &Format) -> bool {
    format.has_drm != Some(true)
        && format.manifest_url.is_none()
        && format
            .protocol
            .as_deref()
            .is_none_or(|protocol| protocol == "https")
        && format
            .url
            .as_deref()
            .and_then(|url| Url::parse(url).ok())
            .is_some_and(|url| {
                let path = url.path().to_ascii_lowercase();
                allowed_url(&url)
                    && !path.contains("/manifest/")
                    && !path.ends_with(".m3u8")
                    && !path.ends_with(".mpd")
            })
}

fn video_codec(format: &Format) -> bool {
    let codec = format.vcodec.as_deref().unwrap_or("");
    let vp9 = codec == "vp9" || codec.starts_with("vp9.") || codec.starts_with("vp09.");
    let avc = codec == "h264" || codec.starts_with("avc1.");
    match format.ext.as_deref() {
        Some("mp4") => vp9 || avc,
        Some("webm") => vp9,
        _ => false,
    }
}

fn audio_codec(format: &Format) -> bool {
    match format.acodec.as_deref() {
        Some("opus") => matches!(format.ext.as_deref(), Some("mp4" | "webm" | "opus" | "ogg")),
        Some("aac" | "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.29") => {
            matches!(format.ext.as_deref(), Some("mp4" | "m4a"))
        }
        _ => false,
    }
}

fn absent(codec: &Option<String>) -> bool {
    codec.as_deref().is_none_or(|codec| codec == "none")
}

fn rank_number(number: Option<f64>) -> u64 {
    number
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| (n * 1000.0) as u64)
        .unwrap_or(0)
}

fn track_rank(format: &Format) -> (u64, u64, u64, u8, u64) {
    (
        rank_number(format.height),
        rank_number(format.width),
        rank_number(format.fps),
        codec_preference(format),
        rank_number(format.tbr),
    )
}

fn quality_label(format: &Format) -> String {
    let Some(height) = format
        .height
        .filter(|height| height.is_finite() && *height > 0.0)
    else {
        return "Unknown".to_owned();
    };
    let label = format!("{}p", height.round() as u64);
    let fps = format
        .fps
        .filter(|fps| fps.is_finite() && *fps > 30.0)
        .map(|fps| fps.round() as u64);
    match fps {
        Some(fps) => format!("{label}{fps}"),
        None => label,
    }
}

fn codec_preference(format: &Format) -> u8 {
    let codec = format.vcodec.as_deref().unwrap_or("");
    if codec == "h264" || codec.starts_with("avc1.") {
        2
    } else {
        1
    }
}

fn rounded(number: Option<f64>) -> u64 {
    number
        .filter(|number| number.is_finite() && *number > 0.0)
        .map(|number| number.round() as u64)
        .unwrap_or(0)
}

/// Every supported format at a distinct resolution/fps, best first. Duplicate
/// codecs for one size collapse to the preferred codec so the menu stays short.
fn build_tracks(formats: Vec<&Format>, info: &VideoInfo) -> Result<Vec<VideoTrack>> {
    let mut candidates = formats;
    candidates.sort_by_key(|format| track_rank(format));
    candidates.reverse();
    let mut seen = Vec::new();
    let mut tracks = Vec::new();
    for format in candidates {
        // fps up to 30 shares one label, so it shares one track.
        let fps = rounded(format.fps);
        let key = (rounded(format.height), if fps > 30 { fps } else { 0 });
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        tracks.push(VideoTrack {
            stream: make_stream(format, info)?,
            label: quality_label(format),
            width: rounded(format.width).min(u64::from(u32::MAX)) as u32,
            height: rounded(format.height).min(u64::from(u32::MAX)) as u32,
        });
    }
    Ok(tracks)
}

pub(super) fn select_tracks(info: &VideoInfo) -> Result<(Vec<VideoTrack>, Option<Stream>)> {
    if info.is_live == Some(true)
        || matches!(
            info.live_status.as_deref(),
            Some("is_live" | "is_upcoming" | "post_live")
        )
    {
        bail!("Live and upcoming streams are not supported by direct playback");
    }
    let audio = info
        .formats
        .iter()
        .filter(|format| direct(format) && absent(&format.vcodec) && audio_codec(format))
        .max_by_key(|format| [rank_number(format.abr), rank_number(format.tbr)]);
    if let Some(audio) = audio {
        let separate: Vec<&Format> = info
            .formats
            .iter()
            .filter(|format| direct(format) && video_codec(format) && absent(&format.acodec))
            .collect();
        if !separate.is_empty() {
            return Ok((
                build_tracks(separate, info)?,
                Some(make_stream(audio, info)?),
            ));
        }
    }
    let combined: Vec<&Format> = info
        .formats
        .iter()
        .filter(|format| direct(format) && video_codec(format) && audio_codec(format))
        .collect();
    if !combined.is_empty() {
        return Ok((build_tracks(combined, info)?, None));
    }
    bail!("No supported direct VP9/AVC video with AAC/Opus audio is available; update yt-dlp or try another video")
}

#[cfg(test)]
pub(super) fn select_streams(info: &VideoInfo) -> Result<(Stream, Option<Stream>)> {
    let (mut videos, audio) = select_tracks(info)?;
    Ok((videos.remove(0).stream, audio))
}

fn make_stream(format: &Format, info: &VideoInfo) -> Result<Stream> {
    let url = format
        .url
        .as_deref()
        .and_then(|url| Url::parse(url).ok())
        .filter(allowed_url)
        .ok_or_else(|| anyhow!("Unsupported playback URL"))?;
    let mut headers = HeaderMap::new();
    for (name, value) in info.http_headers.iter().chain(format.http_headers.iter()) {
        let lower = name.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "user-agent" | "referer" | "origin" | "accept" | "accept-language"
        ) {
            continue;
        }
        if value.len() > 2048 || !value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            continue;
        }
        if matches!(lower.as_str(), "referer" | "origin") {
            let valid = Url::parse(value).ok().is_some_and(|url| {
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port_or_known_default() == Some(443)
                    && matches!(
                        url.host_str(),
                        Some("www.youtube.com" | "youtube.com" | "music.youtube.com")
                    )
                    && url.query().is_none()
                    && url.fragment().is_none()
            });
            if !valid {
                continue;
            }
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            headers.insert(name, value);
        }
    }
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    Ok(Stream { url, headers })
}
