use std::collections::{BTreeMap, BTreeSet};

use super::{PlaybackError, TrackError};
use crate::platform::logging;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use url::Url;

use super::extract::{Format, SubtitleFormat, VideoInfo};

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

pub(super) struct AudioTrack {
    pub(super) stream: Stream,
    pub(super) label: String,
}

pub(super) struct Subtitle {
    pub(super) url: Url,
    pub(super) label: String,
    pub(super) srclang: String,
}

pub(super) struct TrackSet {
    pub(super) videos: Vec<VideoTrack>,
    pub(super) audio: Vec<AudioTrack>,
    pub(super) subtitles: Vec<Subtitle>,
}

pub(super) type SelectedTracks = (Vec<VideoTrack>, Vec<AudioTrack>, Vec<Subtitle>);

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
    https_origin(url)
        && url
            .host_str()
            .is_some_and(|host| host == "googlevideo.com" || host.ends_with(".googlevideo.com"))
}

fn https_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.fragment().is_none()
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

fn build_tracks(formats: Vec<&Format>, info: &VideoInfo) -> Result<Vec<VideoTrack>, PlaybackError> {
    let mut candidates = formats;
    candidates.sort_by_key(|format| track_rank(format));
    candidates.reverse();
    let mut seen = Vec::new();
    let mut tracks = Vec::new();
    for format in candidates {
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

fn descriptive(format: &Format) -> bool {
    format
        .language_preference
        .is_some_and(|preference| preference <= -10)
}

fn note_has_original(note: &str) -> bool {
    note.split(|character: char| !character.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("original"))
}

fn original(format: &Format) -> bool {
    format
        .language_preference
        .is_some_and(|preference| preference >= 10)
        || format
            .format_note
            .as_deref()
            .and_then(|note| note.split(',').next())
            .is_some_and(note_has_original)
}

fn replace_ascii_case_insensitive(text: &str, needle: &str, replacement: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut result = String::new();
    let mut start = 0;
    while let Some(offset) = lower[start..].find(needle) {
        let index = start + offset;
        result.push_str(&text[start..index]);
        result.push_str(replacement);
        start = index + needle.len();
    }
    result.push_str(&text[start..]);
    result
}

fn audio_label(format: &Format, is_original: bool) -> String {
    let first = format
        .format_note
        .as_deref()
        .unwrap_or("")
        .split(',')
        .next()
        .unwrap_or("")
        .trim();
    let mut cleaned = replace_ascii_case_insensitive(first, "(default)", "");
    cleaned = replace_ascii_case_insensitive(&cleaned, "(original)", "");
    let mut label = cleaned
        .split_whitespace()
        .filter(|word| {
            !word
                .trim_matches(|character: char| !character.is_alphanumeric())
                .eq_ignore_ascii_case("original")
        })
        .collect::<Vec<_>>()
        .join(" ");
    label = replace_ascii_case_insensitive(&label, " - dubbed-auto", " (auto-dubbed)");
    label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    label = label
        .trim_matches(|character: char| {
            character.is_whitespace() || matches!(character, '-' | '–' | '—' | ',' | '|' | '/')
        })
        .to_owned();
    let quality_only = label.is_empty()
        || matches!(
            label.to_ascii_lowercase().as_str(),
            "low" | "medium" | "high" | "tiny" | "small" | "large"
        );
    if quality_only {
        label = format
            .language
            .as_deref()
            .map(str::trim)
            .filter(|language| !language.is_empty())
            .unwrap_or("Audio")
            .to_owned();
    }
    if is_original {
        label.push_str(" (Original)");
    }
    label
}

fn audio_rank(format: &Format) -> (u8, u64, u64) {
    (
        u8::from(original(format)),
        rank_number(format.abr),
        rank_number(format.tbr),
    )
}

fn select_audio(info: &VideoInfo) -> Result<Vec<AudioTrack>, PlaybackError> {
    let mut selected: BTreeMap<String, &Format> = BTreeMap::new();
    for format in info.formats.iter().filter(|format| {
        direct(format) && absent(&format.vcodec) && audio_codec(format) && !descriptive(format)
    }) {
        let key = format
            .language
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        match selected.get(&key) {
            Some(current) if audio_rank(format) > audio_rank(current) => {
                selected.insert(key, format);
            }
            Some(_) => {}
            None => {
                selected.insert(key, format);
            }
        }
    }
    let mut tracks = selected
        .into_values()
        .map(|format| {
            let is_original = original(format);
            Ok((
                is_original,
                AudioTrack {
                    stream: make_stream(format, info)?,
                    label: audio_label(format, is_original),
                },
            ))
        })
        .collect::<Result<Vec<_>, PlaybackError>>()?;
    tracks.sort_by(|(left_original, left), (right_original, right)| {
        (!*left_original, &left.label).cmp(&(!*right_original, &right.label))
    });
    Ok(tracks.into_iter().map(|(_, track)| track).collect())
}

pub(super) fn allowed_subtitle_url(url: &Url) -> bool {
    https_origin(url) && url.host_str().is_some()
}

fn subtitle_entry(entry: &SubtitleFormat) -> Option<(&SubtitleFormat, Url)> {
    if entry.ext.as_deref() != Some("vtt") {
        return None;
    }
    let url = entry.url.as_deref().and_then(|url| Url::parse(url).ok())?;
    allowed_subtitle_url(&url).then_some((entry, url))
}

fn subtitle_name(entry: &SubtitleFormat, fallback: &str) -> String {
    entry
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn auto_original(url: &Url) -> bool {
    !url.query_pairs()
        .any(|(name, value)| name == "tlang" && !value.is_empty())
}

fn strip_original_suffix(label: &str) -> &str {
    const SUFFIX: &str = " (original)";
    let label = label.trim();
    if label.to_ascii_lowercase().ends_with(SUFFIX) {
        label[..label.len() - SUFFIX.len()].trim_end()
    } else {
        label
    }
}

fn sort_subtitles(subtitles: &mut [Subtitle]) {
    subtitles.sort_by(|left, right| {
        left.label
            .to_ascii_lowercase()
            .cmp(&right.label.to_ascii_lowercase())
            .then_with(|| left.srclang.cmp(&right.srclang))
    });
}

fn select_subtitles(info: &VideoInfo) -> Vec<Subtitle> {
    let mut manual = Vec::new();
    let mut seen_languages = BTreeSet::new();
    if let Some(languages) = &info.subtitles {
        for (language, entries) in languages {
            let language = language.trim();
            if language.is_empty() || seen_languages.contains(&language.to_ascii_lowercase()) {
                continue;
            }
            let Some((entry, url)) = entries.iter().find_map(subtitle_entry) else {
                continue;
            };
            seen_languages.insert(language.to_ascii_lowercase());
            manual.push(Subtitle {
                url,
                label: subtitle_name(entry, language),
                srclang: language.to_owned(),
            });
        }
    }
    sort_subtitles(&mut manual);
    let mut original = Vec::new();
    let mut translated = Vec::new();
    let mut seen_urls = BTreeSet::new();
    if let Some(languages) = &info.automatic_captions {
        for (language, entries) in languages {
            let key = language.trim();
            if key.is_empty() {
                continue;
            }
            let Some((entry, url)) = entries.iter().find_map(subtitle_entry) else {
                continue;
            };
            let srclang = key.strip_suffix("-orig").unwrap_or(key);
            if srclang.is_empty()
                || seen_languages.contains(&srclang.to_ascii_lowercase())
                || !seen_urls.insert(url.as_str().to_owned())
            {
                continue;
            }
            seen_languages.insert(srclang.to_ascii_lowercase());
            if auto_original(&url) {
                let name = subtitle_name(entry, srclang);
                let base = strip_original_suffix(&name);
                original.push(Subtitle {
                    url,
                    label: format!("{base} (auto-generated)"),
                    srclang: srclang.to_owned(),
                });
            } else {
                let base = subtitle_name(entry, srclang);
                translated.push(Subtitle {
                    url,
                    label: format!("{base} (auto-translated)"),
                    srclang: srclang.to_owned(),
                });
            }
        }
    }
    sort_subtitles(&mut original);
    sort_subtitles(&mut translated);
    manual.extend(original);
    manual.extend(translated);
    manual
}

pub(super) fn select_tracks(info: &VideoInfo) -> Result<SelectedTracks, PlaybackError> {
    if info.is_live == Some(true)
        || matches!(
            info.live_status.as_deref(),
            Some("is_live" | "is_upcoming" | "post_live")
        )
    {
        logging::warn("playback tracks unavailable reason=live");
        return Err(PlaybackError::Tracks(TrackError::Live));
    }
    let subtitles = select_subtitles(info);
    let audio = select_audio(info)?;
    if !audio.is_empty() {
        let separate: Vec<&Format> = info
            .formats
            .iter()
            .filter(|format| direct(format) && video_codec(format) && absent(&format.acodec))
            .collect();
        if !separate.is_empty() {
            return Ok((build_tracks(separate, info)?, audio, subtitles));
        }
    }
    let combined: Vec<&Format> = info
        .formats
        .iter()
        .filter(|format| direct(format) && video_codec(format) && audio_codec(format))
        .collect();
    if !combined.is_empty() {
        return Ok((build_tracks(combined, info)?, Vec::new(), subtitles));
    }
    logging::warn(format!(
        "playback tracks unavailable reason=no_supported_formats formats={}",
        info.formats.len()
    ));
    Err(PlaybackError::Tracks(TrackError::NoSupported))
}

#[cfg(test)]
pub(super) fn select_streams(info: &VideoInfo) -> Result<(Stream, Vec<Stream>), PlaybackError> {
    let (mut videos, audio, _) = select_tracks(info)?;
    Ok((
        videos.remove(0).stream,
        audio.into_iter().map(|track| track.stream).collect(),
    ))
}

fn make_stream(format: &Format, info: &VideoInfo) -> Result<Stream, PlaybackError> {
    let url = format
        .url
        .as_deref()
        .and_then(|url| Url::parse(url).ok())
        .filter(allowed_url)
        .ok_or_else(|| {
            logging::warn("playback tracks unavailable reason=unsupported_url");
            PlaybackError::Tracks(TrackError::UnsupportedUrl)
        })?;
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
                https_origin(&url)
                    && matches!(
                        url.host_str(),
                        Some("www.youtube.com" | "youtube.com" | "music.youtube.com")
                    )
                    && url.query().is_none()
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
