use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    }) || history
        .first()
        .is_none_or(|seen| seen.video_id != video.video_id || seen.duration != video.duration);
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

#[derive(Debug)]
pub(crate) struct InvalidVideoId;

pub(crate) fn validate_video_id(id: &str) -> Result<(), InvalidVideoId> {
    (id.len() == 11 && valid_id_body(id))
        .then_some(())
        .ok_or(InvalidVideoId)
}

pub(crate) fn valid_channel_id(channel_id: &str) -> bool {
    !channel_id.is_empty() && valid_id_body(channel_id)
}

fn valid_id_body(id: &str) -> bool {
    id.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn parse_iso_duration(value: &str) -> Option<u64> {
    let input = value.strip_prefix('P')?;
    let (date, time) = input.split_once('T').unwrap_or((input, ""));
    let mut total = 0_u64;
    let sections: [(&str, &[(char, u64)]); 2] = [
        (date, &[('D', 86_400)]),
        (time, &[('H', 3_600), ('M', 60), ('S', 1)]),
    ];
    for (part, units) in sections {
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
            video.duration = item.duration.or(video.duration);
            video.view_count = item.view_count.or(video.view_count);
        }
    }
}

fn newest_first(a: &Video, b: &Video) -> Ordering {
    b.published_at
        .cmp(&a.published_at)
        .then_with(|| a.video_id.cmp(&b.video_id))
}

pub(crate) fn sort_videos(items: &mut [Video]) {
    items.sort_by(newest_first);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum FeedSort {
    #[default]
    Newest,
    Oldest,
    MostViewed,
}

impl FeedSort {
    pub(crate) const ALL: [Self; 3] = [Self::Newest, Self::Oldest, Self::MostViewed];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::MostViewed => "Most viewed",
        }
    }

    pub(crate) fn compare(self, a: &Video, b: &Video) -> Ordering {
        match self {
            Self::Newest => b.published_at.cmp(&a.published_at),
            Self::Oldest => a.published_at.cmp(&b.published_at),
            Self::MostViewed => b.view_count.cmp(&a.view_count),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum UploadDateFilter {
    #[default]
    Any,
    LastDay,
    LastWeek,
    LastMonth,
    LastYear,
    Custom,
}

impl UploadDateFilter {
    pub(crate) const ALL: [Self; 6] = [
        Self::Any,
        Self::LastDay,
        Self::LastWeek,
        Self::LastMonth,
        Self::LastYear,
        Self::Custom,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::LastDay => "Last 24 hours",
            Self::LastWeek => "Last 7 days",
            Self::LastMonth => "Last 30 days",
            Self::LastYear => "Last year",
            Self::Custom => "Custom range",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FeedOptions {
    pub(crate) sort: FeedSort,
    pub(crate) upload_date: UploadDateFilter,
    pub(crate) custom_from: Option<NaiveDate>,
    pub(crate) custom_to: Option<NaiveDate>,
    pub(crate) excluded_channels: HashSet<String>,
}

fn day_bound(date: Option<NaiveDate>, end_of_day: bool) -> Option<DateTime<Utc>> {
    let date = if end_of_day { date?.succ_opt()? } else { date? };
    date.and_hms_opt(0, 0, 0).map(|value| value.and_utc())
}

fn year_start(year: i32) -> Option<DateTime<Utc>> {
    day_bound(NaiveDate::from_ymd_opt(year, 1, 1), false)
}

impl FeedOptions {
    pub(crate) fn date_bounds(
        &self,
        now: DateTime<Utc>,
    ) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        match self.upload_date {
            UploadDateFilter::Any => (None, None),
            UploadDateFilter::LastDay => (Some(now - Duration::days(1)), None),
            UploadDateFilter::LastWeek => (Some(now - Duration::days(7)), None),
            UploadDateFilter::LastMonth => (Some(now - Duration::days(30)), None),
            UploadDateFilter::LastYear => {
                let year = now.year();
                (year_start(year - 1), year_start(year))
            }
            UploadDateFilter::Custom => (
                day_bound(self.custom_from, false),
                day_bound(self.custom_to, true),
            ),
        }
    }

    pub(crate) fn includes(
        &self,
        video: &Video,
        since: Option<DateTime<Utc>>,
        until: Option<DateTime<Utc>>,
    ) -> bool {
        !self.excluded_channels.contains(&video.channel_id)
            && since.is_none_or(|since| video.published_at >= since)
            && until.is_none_or(|until| video.published_at < until)
    }

    pub(crate) fn retain_channels(&mut self, selected: &HashSet<String>) {
        self.excluded_channels
            .retain(|channel_id| selected.contains(channel_id));
    }

    pub(crate) fn filtered(&self) -> bool {
        !self.excluded_channels.is_empty() || self.upload_date != UploadDateFilter::Any
    }
}

#[cfg(test)]
mod tests {
    use super::{
        merge_video_metadata, parse_iso_duration, record_watch_progress, resume_position_seconds,
        sort_videos, watched_fraction, watched_fraction_for, FeedOptions, FeedSort, LocalState,
        Profile, Subscription, UploadDateFilter, Video, VideoMetadata, WatchProgress,
        WATCH_HISTORY_LIMIT,
    };
    use chrono::{DateTime, NaiveDate, Utc};
    use std::collections::{BTreeMap, HashSet};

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
    fn iso_durations_parse_date_and_time_units() {
        assert_eq!(parse_iso_duration("PT2M3S"), Some(123));
        assert_eq!(parse_iso_duration("P1DT2H3M4S"), Some(93_784));
        assert_eq!(parse_iso_duration("PT1H30M"), Some(5_400));
        assert_eq!(parse_iso_duration("not-a-duration"), None);
        assert_eq!(parse_iso_duration("P1Y"), None);
        assert_eq!(parse_iso_duration("P1M"), None);
        assert_eq!(parse_iso_duration("P1W"), None);
        assert_eq!(parse_iso_duration("P1Y2M3DT4H"), None);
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
    fn metadata_merge_keeps_cached_values_for_absent_fields() {
        let mut videos = vec![synthetic_video("cached")];
        videos[0].duration = Some(120);
        videos[0].view_count = Some(1_000);
        let item = |video_id: &str, duration, view_count| VideoMetadata {
            video_id: video_id.into(),
            duration,
            view_count,
        };
        merge_video_metadata(&mut videos, vec![item("Abc_-012345", None, None)]);
        assert_eq!(videos[0].duration, Some(120));
        assert_eq!(videos[0].view_count, Some(1_000));
        merge_video_metadata(&mut videos, vec![item("Abc_-012345", Some(60), None)]);
        assert_eq!(videos[0].duration, Some(60));
        assert_eq!(videos[0].view_count, Some(1_000));
        merge_video_metadata(&mut videos, vec![item("Abc_-012345", Some(30), Some(25))]);
        assert_eq!(videos[0].duration, Some(30));
        assert_eq!(videos[0].view_count, Some(25));
        merge_video_metadata(&mut videos, vec![item("unrelated11", Some(1), Some(1))]);
        assert_eq!(videos[0].duration, Some(30));
        assert_eq!(videos[0].view_count, Some(25));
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

    #[test]
    fn feed_sort_orders_dates_and_views_with_stable_ties() {
        let time = |value: &str| -> DateTime<Utc> {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        let video = |id: &str, published: &str, views: Option<u64>| Video {
            video_id: id.into(),
            channel_id: "channel".into(),
            title: id.into(),
            channel_title: "channel".into(),
            published_at: time(published),
            thumbnail_url: None,
            duration: None,
            view_count: views,
        };
        let videos = vec![
            video("b", "2024-01-01T00:00:00Z", Some(50)),
            video("a", "2024-02-01T00:00:00Z", None),
            video("c", "2024-01-01T00:00:00Z", Some(50)),
            video("d", "2024-03-01T00:00:00Z", Some(10)),
        ];
        let ids = |sort: FeedSort| {
            let mut items: Vec<_> = videos.clone();
            items.sort_by(|a, b| sort.compare(a, b));
            items
                .into_iter()
                .map(|video| video.video_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(FeedSort::Newest), ["d", "a", "b", "c"]);
        assert_eq!(ids(FeedSort::Oldest), ["b", "c", "a", "d"]);
        assert_eq!(ids(FeedSort::MostViewed), ["b", "c", "d", "a"]);
    }

    #[test]
    fn feed_options_filter_channels_and_upload_date_bounds() {
        let time = |value: &str| -> DateTime<Utc> {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        let now = time("2024-06-15T12:00:00Z");
        let video = |channel: &str, published: &str| Video {
            video_id: "Abc_-012345".into(),
            channel_id: channel.into(),
            title: "video".into(),
            channel_title: "channel".into(),
            published_at: time(published),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        };
        let mut options = FeedOptions::default();
        let in_range = |options: &FeedOptions, video: &Video| {
            let (since, until) = options.date_bounds(now);
            options.includes(video, since, until)
        };
        let recent = video("a", "2024-06-14T13:00:00Z");
        let old = video("a", "2024-05-01T00:00:00Z");
        let last_year = video("a", "2023-12-31T23:59:59Z");
        let start_of_last_year = video("a", "2023-01-01T00:00:00Z");
        let before_last_year = video("a", "2022-12-31T23:59:59Z");
        let start_of_this_year = video("a", "2024-01-01T00:00:00Z");
        let other = video("b", "2024-06-14T13:00:00Z");
        assert!(
            in_range(&options, &recent) && in_range(&options, &old) && in_range(&options, &other)
        );
        options.excluded_channels.insert("a".into());
        assert!(
            !in_range(&options, &recent) && !in_range(&options, &old) && in_range(&options, &other)
        );
        options.excluded_channels.clear();
        options.upload_date = UploadDateFilter::LastDay;
        assert!(in_range(&options, &recent) && !in_range(&options, &old));
        options.upload_date = UploadDateFilter::LastWeek;
        assert!(in_range(&options, &recent) && !in_range(&options, &old));
        options.upload_date = UploadDateFilter::LastMonth;
        assert!(!in_range(&options, &old));
        options.upload_date = UploadDateFilter::LastYear;
        assert!(
            in_range(&options, &last_year)
                && in_range(&options, &start_of_last_year)
                && !in_range(&options, &before_last_year)
                && !in_range(&options, &start_of_this_year)
                && !in_range(&options, &old)
                && !in_range(&options, &recent)
        );
        options.upload_date = UploadDateFilter::Custom;
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        options.custom_from = Some(date(2024, 5, 1));
        options.custom_to = Some(date(2024, 5, 1));
        assert!(in_range(&options, &old) && !in_range(&options, &recent));
        options.custom_from = Some(date(2024, 5, 2));
        assert!(!in_range(&options, &old));
        options.custom_from = None;
        options.custom_to = Some(date(2024, 6, 13));
        assert!(!in_range(&options, &recent) && in_range(&options, &old));
        options.custom_to = None;
        assert!(in_range(&options, &recent));
        options.excluded_channels = HashSet::from(["a".into(), "b".into()]);
        options.retain_channels(&HashSet::from(["b".into()]));
        assert_eq!(options.excluded_channels, HashSet::from(["b".into()]));
        assert!(options.filtered());
    }
}
