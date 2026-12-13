use serde::Serialize;
use std::time::{Duration, Instant};

// activity types (Discord.ActivityTypes): Playing=0, Streaming=1,
// Listening=2, Watching=3. older GameSDK docs listed Watching=2, which
// current clients render as Listening; 3 is the value they map to Watching.
pub(crate) const ACTIVITY_TYPE_PLAYING: u32 = 0;
pub(crate) const ACTIVITY_TYPE_WATCHING: u32 = 3;

pub(crate) const LOGO_LIGHT_KEY: &str = "logo_light";
pub(crate) const LOGO_DARK_KEY: &str = "logo_dark";
pub(crate) const LOGO_LIGHT_SM_KEY: &str = "logo_light_sm";
pub(crate) const LOGO_DARK_SM_KEY: &str = "logo_dark_sm";
pub(crate) const SLEEPING_KEY: &str = "sleeping";

pub(crate) const AFK_AFTER: Duration = Duration::from_secs(300);

pub(crate) fn logo_key(dark: bool) -> &'static str {
    if dark {
        LOGO_LIGHT_KEY
    } else {
        LOGO_DARK_KEY
    }
}

pub(crate) fn logo_sm_key(dark: bool) -> &'static str {
    if dark {
        LOGO_LIGHT_SM_KEY
    } else {
        LOGO_DARK_SM_KEY
    }
}

pub(crate) fn theme_hover_text(dark: bool) -> &'static str {
    if dark {
        "This user is on dark theme!"
    } else {
        "Light theme, ew."
    }
}

pub(crate) fn is_sleeping(last_input: Option<Instant>, now: Instant) -> bool {
    last_input.is_some_and(|last| now.duration_since(last) >= AFK_AFTER)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) report_ms: i64,
    pub(crate) position_secs: u64,
    pub(crate) duration_secs: u64,
    pub(crate) paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoSnap {
    pub(crate) title: String,
    pub(crate) channel: String,
    pub(crate) anchor: Option<Anchor>,
    pub(crate) opened_ms: i64,
    pub(crate) duration_secs: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub(crate) dark: bool,
    pub(crate) now_ms: i64,
    pub(crate) video: Option<VideoSnap>,
    pub(crate) settings_visible: bool,
    pub(crate) sleeping: bool,
    pub(crate) main_since_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Timestamps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) end: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Assets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) large_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) small_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) small_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Activity {
    #[serde(rename = "type")]
    pub(crate) activity_type: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) timestamps: Option<Timestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) assets: Option<Assets>,
    pub(crate) instance: bool,
}

fn truncate128(text: &str) -> String {
    if text.len() <= 128 {
        return text.to_owned();
    }
    let mut end = 128;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn non_empty_truncated(text: &str) -> Option<String> {
    let truncated = truncate128(text);
    (!truncated.is_empty()).then_some(truncated)
}

// Discord throttles SET_ACTIVITY (~15s per client in practice, less in
// docs), so rapid text-only changes queue behind the throttler and make
// every later swap lag; dots are cosmetic, cycling every 4s.
pub(crate) fn animated_dots(now_ms: i64) -> &'static str {
    ["", ".", "..", "..."][(now_ms / 4000).rem_euclid(4) as usize]
}

fn strip_trailing_dots(state: &str) -> &str {
    state.trim_end_matches('.')
}

// identity change deserving an immediate send despite the cooldown:
// type/details/state (dots stripped)/assets/timestamps-presence differ.
// timestamps values themselves and dot-only state changes are cosmetic.
pub(super) fn priority_change(prev: &Option<Option<Activity>>, next: &Option<Activity>) -> bool {
    let Some(prev_activity) = prev.as_ref() else {
        return true;
    };
    match (prev_activity, next) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(previous), Some(current)) => {
            previous.activity_type != current.activity_type
                || previous.details != current.details
                || previous.state.as_deref().map(strip_trailing_dots)
                    != current.state.as_deref().map(strip_trailing_dots)
                || previous.assets != current.assets
                || previous.timestamps.is_some() != current.timestamps.is_some()
                || previous.instance != current.instance
        }
    }
}

fn video_timestamps(video: &VideoSnap, _now_ms: i64) -> Option<Timestamps> {
    match video.anchor {
        // paused: omit timestamps entirely (no bar, no warp on resend);
        // presence text stays. playing anchors below keep the bar.
        Some(anchor) if anchor.paused => None,
        Some(anchor) => {
            let report = anchor.report_ms;
            let start = report - (anchor.position_secs as i64) * 1000;
            let end = if anchor.duration_secs > anchor.position_secs {
                Some(start + (anchor.duration_secs as i64) * 1000)
            } else if anchor.duration_secs == anchor.position_secs && anchor.duration_secs > 0 {
                Some(report)
            } else {
                None
            };
            Some(Timestamps {
                start: Some(start),
                end,
            })
        }
        None => Some(Timestamps {
            start: Some(video.opened_ms),
            end: video
                .duration_secs
                .map(|duration| video.opened_ms + (duration as i64) * 1000),
        }),
    }
}

pub(crate) fn build_activity(snapshot: &Snapshot) -> Activity {
    if let Some(video) = &snapshot.video {
        return Activity {
            activity_type: ACTIVITY_TYPE_WATCHING,
            details: non_empty_truncated(&video.title),
            state: non_empty_truncated(&video.channel),
            timestamps: video_timestamps(video, snapshot.now_ms),
            // external thumbnails dropped: current clients reject
            // mp:external; large image is the static theme logo. revisit later.
            assets: Some(Assets {
                large_image: Some(logo_key(snapshot.dark).into()),
                large_text: Some("Now watching".into()),
                small_image: Some(logo_sm_key(snapshot.dark).into()),
                small_text: Some(theme_hover_text(snapshot.dark).into()),
            }),
            instance: false,
        };
    }
    let base = if snapshot.sleeping {
        "Sleeping"
    } else if snapshot.settings_visible {
        "In settings"
    } else {
        "Scrolling"
    };
    Activity {
        activity_type: ACTIVITY_TYPE_PLAYING,
        details: Some("Exploring their feed".into()),
        state: Some(format!("{base}{}", animated_dots(snapshot.now_ms))),
        timestamps: Some(Timestamps {
            start: Some(snapshot.main_since_ms),
            end: None,
        }),
        assets: Some(Assets {
            large_image: Some(logo_key(snapshot.dark).into()),
            large_text: Some(theme_hover_text(snapshot.dark).into()),
            small_image: snapshot.sleeping.then(|| SLEEPING_KEY.to_owned()),
            small_text: snapshot.sleeping.then(|| "Idle".to_owned()),
        }),
        instance: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            dark: true,
            now_ms: 10_000,
            video: None,
            settings_visible: false,
            sleeping: false,
            main_since_ms: 2_000,
        }
    }

    fn video_snapshot() -> (Snapshot, VideoSnap) {
        let video = VideoSnap {
            title: "A title".into(),
            channel: "A channel".into(),
            anchor: None,
            opened_ms: 1_000,
            duration_secs: Some(100),
        };
        let mut snap = snapshot();
        snap.video = Some(video.clone());
        (snap, video)
    }

    #[test]
    fn video_activity_uses_static_theme_logo_and_padded_small() {
        let (mut snap, _video) = video_snapshot();
        let activity = build_activity(&snap);
        assert_eq!(activity.activity_type, ACTIVITY_TYPE_WATCHING);
        assert_eq!(activity.details.as_deref(), Some("A title"));
        assert_eq!(activity.state.as_deref(), Some("A channel"));
        let value = serde_json::to_value(&activity).unwrap();
        assert_eq!(value["instance"], false);
        assert_eq!(value["timestamps"]["start"], 1_000);
        assert_eq!(value["timestamps"]["end"], 101_000);
        assert_eq!(value["assets"]["large_image"], LOGO_LIGHT_KEY);
        assert_eq!(value["assets"]["small_image"], LOGO_LIGHT_SM_KEY);
        assert_eq!(value["assets"]["large_text"], "Now watching");
        assert_eq!(value["assets"]["small_text"], "This user is on dark theme!");
        snap.dark = false;
        let activity = build_activity(&snap);
        assert_eq!(
            activity.assets.as_ref().unwrap().large_image.as_deref(),
            Some(LOGO_DARK_KEY)
        );
        assert_eq!(
            activity.assets.as_ref().unwrap().small_image.as_deref(),
            Some(LOGO_DARK_SM_KEY)
        );
        assert_eq!(
            activity.assets.as_ref().unwrap().small_text.as_deref(),
            Some("Light theme, ew.")
        );
    }

    #[test]
    fn video_timestamps_follow_playing_anchor() {
        let (mut snap, mut video) = video_snapshot();
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 10,
            duration_secs: 100,
            paused: false,
        });
        snap.video = Some(video);
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(40_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, Some(140_000));
    }

    #[test]
    fn video_timestamps_paused_anchor_omits_timestamps() {
        let (mut snap, mut video) = video_snapshot();
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 10,
            duration_secs: 100,
            paused: true,
        });
        snap.video = Some(video.clone());
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps, None);
        let value = serde_json::to_value(&activity).unwrap();
        assert!(value.get("timestamps").is_none());
        assert_eq!(activity.details.as_deref(), Some("A title"));
        // resending later at a different now_ms must not warp anything:
        // rebuilding the same paused snapshot is identical.
        snap.now_ms = 999_999;
        let rebuilt = build_activity(&snap);
        assert_eq!(rebuilt, activity);
        // playing anchor at finished position still ends at report time.
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 100,
            duration_secs: 100,
            paused: false,
        });
        snap.video = Some(video);
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(-50_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, Some(50_000));
    }

    #[test]
    fn truncation_is_128_bytes_on_char_boundaries() {
        assert_eq!(truncate128(&"a".repeat(200)).len(), 128);
        let unicode = truncate128(&"é".repeat(100));
        assert_eq!(unicode.len(), 128);
        assert_eq!(unicode.chars().count(), 64);
        // 127 ascii + one 4-byte emoji straddling the limit: drop the emoji.
        let mixed = format!("{}🎬", "a".repeat(127));
        let truncated = truncate128(&mixed);
        assert_eq!(truncated.len(), 127);
    }

    #[test]
    fn logo_keys_follow_theme() {
        assert_eq!(logo_key(true), "logo_light");
        assert_eq!(logo_key(false), "logo_dark");
        assert_eq!(logo_sm_key(true), "logo_light_sm");
        assert_eq!(logo_sm_key(false), "logo_dark_sm");
        assert_eq!(theme_hover_text(true), "This user is on dark theme!");
        assert_eq!(theme_hover_text(false), "Light theme, ew.");
    }

    #[test]
    fn dots_cycle_zero_to_three_each_four_seconds() {
        assert_eq!(animated_dots(0), "");
        assert_eq!(animated_dots(3_999), "");
        assert_eq!(animated_dots(4_000), ".");
        assert_eq!(animated_dots(8_000), "..");
        assert_eq!(animated_dots(12_000), "...");
        assert_eq!(animated_dots(16_000), "");
    }

    #[test]
    fn priority_change_classifies_identity_vs_cosmetic() {
        fn main_activity(state: &str) -> Activity {
            Activity {
                activity_type: ACTIVITY_TYPE_PLAYING,
                details: Some("Exploring their feed".into()),
                state: Some(state.into()),
                timestamps: Some(Timestamps {
                    start: Some(1_000),
                    end: None,
                }),
                assets: Some(Assets {
                    large_image: Some(LOGO_LIGHT_KEY.into()),
                    large_text: Some(theme_hover_text(true).into()),
                    small_image: None,
                    small_text: None,
                }),
                instance: false,
            }
        }
        let prev = Some(Some(main_activity("Scrolling")));
        // dots-only change is cosmetic.
        assert!(!priority_change(
            &prev,
            &Some(main_activity("Scrolling..."))
        ));
        // identical is not priority.
        assert!(!priority_change(&prev, &Some(main_activity("Scrolling"))));
        // timestamps-only (values) change is cosmetic.
        let mut moved = main_activity("Scrolling");
        moved.timestamps = Some(Timestamps {
            start: Some(9_999),
            end: Some(19_999),
        });
        assert!(!priority_change(&prev, &Some(moved)));
        // type change is priority.
        let mut watching = main_activity("Scrolling");
        watching.activity_type = ACTIVITY_TYPE_WATCHING;
        assert!(priority_change(&prev, &Some(watching)));
        // details change is priority.
        let mut titled = main_activity("Scrolling");
        titled.details = Some("A title".into());
        assert!(priority_change(&prev, &Some(titled)));
        // state base change (not dots) is priority.
        assert!(priority_change(&prev, &Some(main_activity("In settings"))));
        // assets change (theme logo swap) is priority.
        let mut themed = main_activity("Scrolling");
        themed.assets.as_mut().unwrap().large_image = Some(LOGO_DARK_KEY.into());
        assert!(priority_change(&prev, &Some(themed)));
        // timestamps presence change is priority.
        let mut bare = main_activity("Scrolling");
        bare.timestamps = None;
        assert!(priority_change(&prev, &Some(bare)));
        // None transitions are priority; None->None is not.
        assert!(priority_change(&prev, &None));
        assert!(priority_change(
            &Some(None),
            &Some(main_activity("Scrolling"))
        ));
        assert!(!priority_change(&Some(None), &None));
        // nothing sent yet is priority.
        assert!(priority_change(&None, &Some(main_activity("Scrolling"))));
        assert!(priority_change(&None, &None));
    }

    #[test]
    fn main_activity_precedence_sleeping_then_settings_then_scrolling() {
        let mut snap = snapshot();
        snap.settings_visible = true;
        assert_eq!(
            build_activity(&snap).state.as_deref(),
            Some("In settings..")
        );
        snap.sleeping = true;
        let activity = build_activity(&snap);
        assert_eq!(activity.state.as_deref(), Some("Sleeping.."));
        assert_eq!(activity.activity_type, ACTIVITY_TYPE_PLAYING);
        assert_eq!(activity.details.as_deref(), Some("Exploring their feed"));
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(2_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, None);
        assert_eq!(
            activity.assets.as_ref().unwrap().small_image.as_deref(),
            Some(SLEEPING_KEY)
        );
        assert_eq!(
            activity.assets.as_ref().unwrap().small_text.as_deref(),
            Some("Idle")
        );
        snap.sleeping = false;
        snap.settings_visible = false;
        let activity = build_activity(&snap);
        assert_eq!(activity.state.as_deref(), Some("Scrolling.."));
        assert_eq!(activity.assets.as_ref().unwrap().small_image, None);
        // main large_text is the theme hover text in every main state
        // (sleeping keeps the moon/'Idle' small image above).
        assert_eq!(
            activity.assets.as_ref().unwrap().large_text.as_deref(),
            Some("This user is on dark theme!")
        );
        snap.dark = false;
        let activity = build_activity(&snap);
        assert_eq!(
            activity.assets.as_ref().unwrap().large_text.as_deref(),
            Some("Light theme, ew.")
        );
    }

    #[test]
    fn sleeping_after_afk_window() {
        let start = Instant::now();
        assert!(!is_sleeping(None, start));
        assert!(!is_sleeping(Some(start), start + Duration::from_secs(299)));
        assert!(is_sleeping(Some(start), start + Duration::from_secs(300)));
    }
}
