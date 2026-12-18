use crate::data::model::{validate_video_id, Subscription, Video};
use chrono::{DateTime, Utc};
use std::borrow::Cow;
use url::Url;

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
    let (divisor, suffix) = if count < 999_950 {
        (1_000_u64, "K")
    } else if count < 999_950_000 {
        (1_000_000, "M")
    } else {
        (1_000_000_000, "B")
    };
    let tenths = (u128::from(count) * 10 + u128::from(divisor) / 2) / u128::from(divisor);
    let whole = tenths / 10;
    let decimal = tenths % 10;
    if decimal == 0 {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}.{decimal}{suffix}")
    }
}

fn format_view_count(count: u64) -> String {
    format!("{} views", abbreviated_count(count))
}

fn thumbnail_url<'a>(video: &'a Video, variant: &str) -> Option<Cow<'a, str>> {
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
        let (source_variant, extension) = file.rsplit_once('.')?;
        if !matches!(extension, "jpg" | "webp")
            || !matches!(
                source_variant,
                "default"
                    | "hqdefault"
                    | "mqdefault"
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
        let path = format!("/{kind}/{id}/{variant}.{extension}");
        url.set_path(&path);
        Some(url.into())
    };
    Some(resolve().map_or_else(|| Cow::Borrowed(source), Cow::Owned))
}

pub(crate) fn video_thumbnail_url(video: &Video) -> Option<Cow<'_, str>> {
    thumbnail_url(video, "mqdefault")
}

pub(crate) fn presence_thumbnail_url(video: &Video) -> Option<Cow<'_, str>> {
    thumbnail_url(video, "hqdefault")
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

pub(crate) fn creator_photo_url<'a>(
    video: &Video,
    subscriptions: &'a [Subscription],
) -> Option<&'a str> {
    subscriptions
        .iter()
        .find(|channel| !video.channel_id.is_empty() && channel.channel_id == video.channel_id)
        .and_then(|channel| channel.thumbnail_url.as_deref())
}

pub(crate) fn video_details(video: &Video, now: DateTime<Utc>) -> String {
    let age = relative_age(video.published_at, now);
    match video.view_count {
        Some(views) => format!("{} · {age}", format_view_count(views)),
        None => age,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        abbreviated_count, creator_photo_url, format_duration, format_view_count, initials,
        presence_thumbnail_url, relative_age, video_details, video_thumbnail_url,
    };
    use crate::data::model::{LocalState, Subscription, Video};
    use chrono::{DateTime, Utc};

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
    fn durations_and_counts_are_formatted() {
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
        assert_eq!(abbreviated_count(999_950), "1M");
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
        video.thumbnail_url = Some("https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg?v=1".into());
        assert_eq!(
            video_thumbnail_url(&video).unwrap(),
            "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg?v=1"
        );
        assert_eq!(
            presence_thumbnail_url(&video).unwrap(),
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg?v=1"
        );
        video.thumbnail_url = Some("https://i.ytimg.com/vi/Abc_-012345/sddefault.jpg?v=1".into());
        assert_eq!(
            presence_thumbnail_url(&video).unwrap(),
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg?v=1"
        );
        for source in [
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
            assert_eq!(presence_thumbnail_url(&video).unwrap(), source);
        }
    }
    #[test]
    fn creator_photos_match_channel_ids_on_legacy_cache() {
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
}
