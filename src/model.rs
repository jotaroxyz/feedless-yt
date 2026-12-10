use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
};
use url::Url;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Profile {
    pub(crate) name: String,
    pub(crate) photo_url: Option<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "YouTube".into(),
            photo_url: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct LocalState {
    #[serde(default)]
    pub(crate) selected_channels: Vec<String>,
    #[serde(default)]
    pub(crate) subscriptions: Option<Vec<Subscription>>,
    #[serde(default)]
    pub(crate) profile: Option<Profile>,
    #[serde(default)]
    pub(crate) videos: Vec<Video>,
    /// videos opened in this app, most recent first; local only, not the
    /// account's YouTube watch history (the Data API exposes no such data).
    #[serde(default)]
    pub(crate) watch_history: Vec<Video>,
    #[serde(default)]
    pub(crate) watch_progress: BTreeMap<String, WatchProgress>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct WatchProgress {
    pub(crate) video_id: String,
    pub(crate) position_seconds: u64,
    #[serde(default)]
    pub(crate) duration_seconds: Option<u64>,
}

pub(crate) const WATCH_HISTORY_LIMIT: usize = 20;

pub(crate) fn record_watch_history(history: &mut Vec<Video>, video: Video) {
    history.retain(|seen| seen.video_id != video.video_id);
    history.insert(0, video);
    history.truncate(WATCH_HISTORY_LIMIT);
}

/// record a playback position; zero does not create an entry. returns whether
/// history or progress changed and the cache should be persisted.
pub(crate) fn record_watch_progress(
    history: &mut Vec<Video>,
    progress: &mut BTreeMap<String, WatchProgress>,
    mut video: Video,
    position_seconds: u64,
    duration_seconds: u64,
) -> bool {
    if position_seconds == 0 || validate_video_id(&video.video_id).is_err() {
        return false;
    }
    let duration = (duration_seconds > 0)
        .then_some(duration_seconds)
        .or(video.duration)
        .or(progress
            .get(&video.video_id)
            .and_then(|saved| saved.duration_seconds))
        .filter(|duration| *duration > 0);
    if video.duration.is_none() {
        video.duration = duration;
    }
    let changed = progress.get(&video.video_id).is_none_or(|saved| {
        saved.position_seconds != position_seconds || saved.duration_seconds != duration
    }) || history.first().map(|first| &first.video_id) != Some(&video.video_id)
        || history
            .iter()
            .find(|seen| seen.video_id == video.video_id)
            .is_none_or(|seen| seen.duration != video.duration);
    progress.insert(
        video.video_id.clone(),
        WatchProgress {
            video_id: video.video_id.clone(),
            position_seconds,
            duration_seconds: duration,
        },
    );
    record_watch_history(history, video);
    progress.retain(|video_id, _| history.iter().any(|seen| &seen.video_id == video_id));
    changed
}

pub(crate) fn watched_fraction(
    position_seconds: u64,
    duration_seconds: Option<u64>,
) -> Option<f32> {
    let duration = duration_seconds.filter(|duration| *duration > 0)?;
    if position_seconds == 0 {
        return None;
    }
    Some((position_seconds as f32 / duration as f32).clamp(0.0, 1.0))
}

pub(crate) fn watched_fraction_for(
    progress: &BTreeMap<String, WatchProgress>,
    video: &Video,
) -> Option<f32> {
    let saved = progress.get(&video.video_id)?;
    watched_fraction(
        saved.position_seconds,
        video.duration.or(saved.duration_seconds),
    )
}

pub(crate) fn resume_position_seconds(
    progress: &BTreeMap<String, WatchProgress>,
    video: &Video,
) -> u64 {
    let Some(saved) = progress.get(&video.video_id) else {
        return 0;
    };
    let duration = video.duration.or(saved.duration_seconds);
    match duration {
        Some(duration) if duration > 0 && saved.position_seconds >= duration => 0,
        _ => saved.position_seconds,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Subscription {
    pub(crate) channel_id: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Video {
    pub(crate) video_id: String,
    #[serde(default)]
    pub(crate) channel_id: String,
    pub(crate) title: String,
    pub(crate) channel_title: String,
    pub(crate) published_at: DateTime<Utc>,
    pub(crate) thumbnail_url: Option<String>,
    #[serde(default)]
    pub(crate) duration: Option<u64>,
    #[serde(default)]
    pub(crate) view_count: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct VideoMetadata {
    pub(crate) video_id: String,
    pub(crate) duration: Option<u64>,
    pub(crate) view_count: Option<u64>,
}

pub(crate) fn initials(name: &str) -> String {
    let value: String = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if value.is_empty() {
        "YT".into()
    } else {
        value
    }
}

pub(crate) fn validate_video_id(id: &str) -> Result<()> {
    if id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err(anyhow!("Invalid YouTube video ID"))
    }
}

pub(crate) fn valid_channel_id(channel_id: &str) -> bool {
    !channel_id.is_empty()
        && channel_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub(crate) fn abbreviated_count(count: u64) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    let units = [(1_000_u64, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    for (index, (divisor, suffix)) in units.iter().enumerate() {
        let tenths = (u128::from(count) * 10 + u128::from(*divisor) / 2) / u128::from(*divisor);
        if tenths >= 10_000 && index + 1 < units.len() {
            continue;
        }
        let whole = tenths / 10;
        let decimal = tenths % 10;
        return if decimal == 0 {
            format!("{whole}{suffix}")
        } else {
            format!("{whole}.{decimal}{suffix}")
        };
    }
    unreachable!()
}

fn format_view_count(count: u64) -> String {
    format!("{} views", abbreviated_count(count))
}

pub(crate) fn creator_photo_url<'a>(
    video: &Video,
    subscriptions: &'a [Subscription],
) -> Option<&'a str> {
    subscriptions
        .iter()
        .find(|channel| !video.channel_id.is_empty() && channel.channel_id == video.channel_id)
        .and_then(|channel| channel.thumbnail_url.as_deref())
}

pub(crate) fn video_thumbnail_url(video: &Video) -> Option<Cow<'_, str>> {
    let source = video.thumbnail_url.as_deref()?;
    let resolve = || {
        let mut url = Url::parse(source).ok()?;
        let host = url.host_str()?;
        if url.scheme() != "https"
            || !(host == "ytimg.com" || host.ends_with(".ytimg.com") || host == "img.youtube.com")
        {
            return None;
        }
        let parts: Vec<_> = url.path_segments()?.collect();
        let [kind @ ("vi" | "vi_webp"), id, file] = parts.as_slice() else {
            return None;
        };
        validate_video_id(id).ok()?;
        let (variant, extension) = file.rsplit_once('.')?;
        if !matches!(extension, "jpg" | "webp")
            || !matches!(
                variant,
                "default"
                    | "hqdefault"
                    | "sddefault"
                    | "0"
                    | "1"
                    | "2"
                    | "3"
                    | "hq1"
                    | "hq2"
                    | "hq3"
                    | "sd1"
                    | "sd2"
                    | "sd3"
            )
        {
            return None;
        }
        // youtube's legacy 4:3 variants can contain padding; mqdefault is widescreen.
        let path = format!("/{kind}/{id}/mqdefault.{extension}");
        url.set_path(&path);
        Some(url.into())
    };
    Some(match resolve() {
        Some(url) => Cow::Owned(url),
        None => Cow::Borrowed(source),
    })
}

fn relative_age(published_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - published_at).num_seconds().max(0);
    for (unit, length) in [
        ("year", 365 * 86_400),
        ("month", 30 * 86_400),
        ("week", 7 * 86_400),
        ("day", 86_400),
        ("hour", 3_600),
        ("minute", 60),
    ] {
        let count = seconds / length;
        if count > 0 {
            return format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
        }
    }
    "Just now".into()
}

pub(crate) fn video_details(video: &Video, now: DateTime<Utc>) -> String {
    let age = relative_age(video.published_at, now);
    match video.view_count {
        Some(views) => format!("{} · {age}", format_view_count(views)),
        None => age,
    }
}

pub(crate) fn parse_iso_duration(value: &str) -> Option<u64> {
    let input = value.strip_prefix('P')?;
    let (date, time) = input.split_once('T').unwrap_or((input, ""));
    let mut total = 0_u64;
    for (part, units) in [
        (date, [('D', 86_400_u64), (' ', 0), (' ', 0)]),
        (time, [('H', 3_600_u64), ('M', 60), ('S', 1)]),
    ] {
        let mut number = String::new();
        for character in part.chars() {
            if character.is_ascii_digit() {
                number.push(character);
            } else {
                let multiplier = units.iter().find(|(unit, _)| *unit == character)?.1;
                let amount: u64 = number.parse().ok()?;
                total = total.checked_add(amount.checked_mul(multiplier)?)?;
                number.clear();
            }
        }
        if !number.is_empty() {
            return None;
        }
    }
    Some(total)
}

pub(crate) fn same_selection(current: &HashSet<String>, requested: &[String]) -> bool {
    current.len() == requested.len() && requested.iter().all(|id| current.contains(id))
}

pub(crate) fn merge_video_metadata(videos: &mut [Video], metadata: Vec<VideoMetadata>) {
    let metadata: HashMap<_, _> = metadata
        .into_iter()
        .map(|item| (item.video_id.clone(), item))
        .collect();
    for video in videos {
        if let Some(item) = metadata.get(&video.video_id) {
            video.duration = item.duration;
            video.view_count = item.view_count;
        }
    }
}

pub(crate) fn sort_videos(items: &mut [Video]) {
    items.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| a.video_id.cmp(&b.video_id))
    });
}

#[cfg(test)]
mod tests {
    use super::{
        creator_photo_url, format_duration, format_view_count, initials, parse_iso_duration,
        record_watch_progress, relative_age, resume_position_seconds, sort_videos, video_details,
        video_thumbnail_url, watched_fraction, watched_fraction_for, LocalState, Profile,
        Subscription, Video, WatchProgress, WATCH_HISTORY_LIMIT,
    };
    use chrono::{DateTime, Utc};
    use std::collections::BTreeMap;

    fn synthetic_video(title: &str) -> Video {
        Video {
            video_id: "Abc_-012345".into(),
            channel_id: "channel-a".into(),
            title: title.into(),
            channel_title: "Example channel".into(),
            published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        }
    }

    #[test]
    fn video_metadata_duration_and_view_counts_are_formatted() {
        assert_eq!(parse_iso_duration("PT2M3S"), Some(123));
        assert_eq!(parse_iso_duration("P1DT2H3M4S"), Some(93_784));
        assert_eq!(parse_iso_duration("not-a-duration"), None);
        assert_eq!(format_duration(3_723), "1:02:03");
        assert_eq!(format_duration(123), "2:03");
        for (count, expected) in [
            (0, "0 views"),
            (999, "999 views"),
            (1_000, "1K views"),
            (1_049, "1K views"),
            (1_050, "1.1K views"),
            (1_234, "1.2K views"),
            (999_949, "999.9K views"),
            (999_950, "1M views"),
            (1_000_000, "1M views"),
            (1_234_567, "1.2M views"),
            (999_949_999, "999.9M views"),
            (999_950_000, "1B views"),
            (1_000_000_000, "1B views"),
            (1_250_000_000, "1.3B views"),
            (u64::MAX, "18446744073.7B views"),
        ] {
            assert_eq!(format_view_count(count), expected, "{count}");
        }
    }

    #[test]
    fn relative_ages_handle_boundaries_plurals_and_future_dates() {
        let now = synthetic_video("date").published_at;
        for (seconds, expected) in [
            (-86_400, "Just now"),
            (0, "Just now"),
            (59, "Just now"),
            (60, "1 minute ago"),
            (120, "2 minutes ago"),
            (3_600, "1 hour ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (2 * 86_400, "2 days ago"),
            (7 * 86_400, "1 week ago"),
            (14 * 86_400, "2 weeks ago"),
            (30 * 86_400, "1 month ago"),
            (60 * 86_400, "2 months ago"),
            (365 * 86_400, "1 year ago"),
            (730 * 86_400, "2 years ago"),
        ] {
            assert_eq!(
                relative_age(now - chrono::Duration::seconds(seconds), now),
                expected
            );
        }
    }

    #[test]
    fn video_details_keep_optional_views_and_duration_out_of_the_age_line() {
        let mut video = synthetic_video("details");
        let now = video.published_at + chrono::Duration::days(1);
        assert_eq!(video_details(&video, now), "1 day ago");
        video.duration = Some(123);
        assert_eq!(video_details(&video, now), "1 day ago");
        video.view_count = Some(1_234);
        assert_eq!(video_details(&video, now), "1.2K views · 1 day ago");
        video.view_count = Some(0);
        assert_eq!(video_details(&video, now), "0 views · 1 day ago");
    }

    #[test]
    fn creator_photos_match_channel_ids_and_legacy_cache_uses_initials() {
        let legacy: LocalState = serde_json::from_str(
            r#"{
            "videos": [{
                "video_id": "Abc_-012345", "title": "legacy",
                "channel_title": "Example channel",
                "published_at": "2024-01-01T00:00:00Z", "thumbnail_url": null
            }]
        }"#,
        )
        .unwrap();
        let mut video = legacy.videos[0].clone();
        let mut subscriptions = vec![Subscription {
            channel_id: "different-channel".into(),
            title: video.channel_title.clone(),
            description: String::new(),
            thumbnail_url: Some("https://example.com/creator.png".into()),
        }];
        assert!(video.channel_id.is_empty());
        assert!(creator_photo_url(&video, &subscriptions).is_none());
        assert_eq!(initials(&video.channel_title), "EC");
        video.channel_id = "channel-a".into();
        assert!(creator_photo_url(&video, &subscriptions).is_none());
        subscriptions[0].channel_id = "channel-a".into();
        assert_eq!(
            creator_photo_url(&video, &subscriptions),
            Some("https://example.com/creator.png")
        );
        subscriptions[0].thumbnail_url = None;
        assert!(creator_photo_url(&video, &subscriptions).is_none());
    }

    #[test]
    fn initials_handle_missing_and_unicode_names() {
        assert_eq!(initials("  "), "YT");
        assert_eq!(initials("example"), "E");
        assert_eq!(initials("  example channel extra "), "EC");
        assert_eq!(initials("éclair 日本"), "É日");
    }

    #[test]
    fn video_thumbnail_urls_replace_only_known_padded_youtube_variants() {
        let mut video = synthetic_video("cached thumbnail");
        assert!(video_thumbnail_url(&video).is_none());
        for host in ["i.ytimg.com", "i1.ytimg.com", "img.youtube.com"] {
            for (kind, extension) in [("vi", "jpg"), ("vi_webp", "webp")] {
                for variant in [
                    "default",
                    "hqdefault",
                    "sddefault",
                    "0",
                    "1",
                    "2",
                    "3",
                    "hq1",
                    "hq2",
                    "hq3",
                    "sd1",
                    "sd2",
                    "sd3",
                ] {
                    video.thumbnail_url = Some(format!(
                        "https://{host}/{kind}/Abc_-012345/{variant}.{extension}?v=1"
                    ));
                    assert_eq!(
                        video_thumbnail_url(&video).unwrap(),
                        format!("https://{host}/{kind}/Abc_-012345/mqdefault.{extension}?v=1")
                    );
                }
            }
        }
        for source in [
            "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hq720.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/maxresdefault.jpg",
            "https://i.ytimg.com/vi_webp/Abc_-012345/maxresdefault.webp",
            "https://i.ytimg.com/vi/Abc_-012345/mq1.jpg",
            "https://example.com/vi/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com.example.com/vi/Abc_-012345/hqdefault.jpg",
            "https://notytimg.com/vi/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com/vi/invalid/hqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-01234!/hqdefault.jpg",
            "https://i.ytimg.com/other/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg/extra",
            "https://i.ytimg.com/vi/Abc_-012345/custom.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.png",
            "https://i.ytimg.com/thumb.jpg",
            "http://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg",
            "not a URL",
        ] {
            video.thumbnail_url = Some(source.into());
            assert_eq!(video_thumbnail_url(&video).unwrap(), source);
        }
    }

    #[test]
    fn feed_state_only_persists_channel_ids() {
        let state = LocalState {
            selected_channels: vec!["channel-a".into()],
            subscriptions: Some(vec![Subscription {
                channel_id: "channel-a".into(),
                title: "Channel".into(),
                description: String::new(),
                thumbnail_url: None,
            }]),
            profile: Some(Profile::default()),
            videos: vec![synthetic_video("cached")],
            watch_history: vec![synthetic_video("watched")],
            watch_progress: BTreeMap::from([(
                "Abc_-012345".into(),
                WatchProgress {
                    video_id: "Abc_-012345".into(),
                    position_seconds: 30,
                    duration_seconds: Some(120),
                },
            )]),
        };
        let json = serde_json::to_string(&state).expect("state serializes");
        assert!(json.contains("channel-a"));
        assert!(!json.contains("refresh_token"));
        assert!(!json.contains("client_secret"));
        let restored: LocalState = serde_json::from_str(&json).expect("cache restores");
        assert_eq!(restored.subscriptions.unwrap().len(), 1);
        assert_eq!(restored.videos.len(), 1);
        assert_eq!(restored.watch_history.len(), 1);
        assert_eq!(restored.watch_progress["Abc_-012345"].position_seconds, 30);
        // legacy caches without the field restore as an empty history.
        let legacy: LocalState =
            serde_json::from_str(r#"{"selected_channels":["channel-a"]}"#).unwrap();
        assert!(legacy.watch_history.is_empty());
        assert!(legacy.watch_progress.is_empty());
    }

    #[test]
    fn watch_history_records_most_recent_first_without_duplicates() {
        use super::{record_watch_history, WATCH_HISTORY_LIMIT};
        let mut history = Vec::new();
        let mut first = synthetic_video("first");
        first.video_id = "firstvideo1".into();
        let mut second = synthetic_video("second");
        second.video_id = "secondvideo".into();
        record_watch_history(&mut history, first.clone());
        record_watch_history(&mut history, second);
        record_watch_history(&mut history, first);
        assert_eq!(
            history
                .iter()
                .map(|video| video.video_id.as_str())
                .collect::<Vec<_>>(),
            ["firstvideo1", "secondvideo"]
        );
        for index in 0..WATCH_HISTORY_LIMIT {
            let mut video = synthetic_video("bulk");
            video.video_id = format!("{index:011}");
            record_watch_history(&mut history, video);
        }
        assert_eq!(history.len(), WATCH_HISTORY_LIMIT);
        assert_eq!(
            history[0].video_id,
            format!("{:011}", WATCH_HISTORY_LIMIT - 1)
        );
    }

    #[test]
    fn watch_progress_clamps_fractions_and_resumes_from_the_saved_position() {
        let mut history = Vec::new();
        let mut progress: BTreeMap<String, WatchProgress> = BTreeMap::new();
        let mut video = synthetic_video("half");
        video.video_id = "halfway1234".into();
        assert!(!record_watch_progress(
            &mut history,
            &mut progress,
            video.clone(),
            0,
            100
        ));
        assert!(history.is_empty() && progress.is_empty());
        assert!(record_watch_progress(
            &mut history,
            &mut progress,
            video.clone(),
            25,
            100
        ));
        assert!(!record_watch_progress(
            &mut history,
            &mut progress,
            video.clone(),
            25,
            100
        ));
        assert_eq!(watched_fraction(25, Some(100)), Some(0.25));
        assert_eq!(watched_fraction(0, Some(100)), None);
        assert_eq!(watched_fraction(25, None), None);
        assert_eq!(watched_fraction(25, Some(0)), None);
        assert_eq!(watched_fraction(250, Some(100)), Some(1.0));
        assert_eq!(watched_fraction_for(&progress, &video), Some(0.25));
        video.duration = Some(50);
        assert_eq!(watched_fraction_for(&progress, &video), Some(0.5));
        assert_eq!(resume_position_seconds(&progress, &video), 25);
        assert!(record_watch_progress(
            &mut history,
            &mut progress,
            video.clone(),
            100,
            100
        ));
        // a finished video restarts instead of resuming at the end.
        assert_eq!(resume_position_seconds(&progress, &video), 0);
        assert_eq!(watched_fraction_for(&progress, &video), Some(1.0));
        for index in 0..WATCH_HISTORY_LIMIT {
            let mut extra = synthetic_video("bulk");
            extra.video_id = format!("{index:011}");
            record_watch_progress(&mut history, &mut progress, extra, 1, 10);
        }
        assert_eq!(history.len(), WATCH_HISTORY_LIMIT);
        assert!(!progress.contains_key("halfway1234"));
        assert_eq!(progress.len(), WATCH_HISTORY_LIMIT);
    }

    #[test]
    fn videos_are_sorted_newest_first_with_a_stable_tie_breaker() {
        let time = |value| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        let mut videos = vec![
            Video {
                video_id: "z".into(),
                channel_id: "channel".into(),
                title: "older".into(),
                channel_title: "channel".into(),
                published_at: time("2024-01-01T00:00:00Z"),
                thumbnail_url: None,
                duration: None,
                view_count: None,
            },
            Video {
                video_id: "a".into(),
                channel_id: "channel".into(),
                title: "newer".into(),
                channel_title: "channel".into(),
                published_at: time("2024-02-01T00:00:00Z"),
                thumbnail_url: None,
                duration: None,
                view_count: None,
            },
        ];
        sort_videos(&mut videos);
        assert_eq!(videos[0].video_id, "a");
        assert_eq!(videos[1].video_id, "z");
    }
}
