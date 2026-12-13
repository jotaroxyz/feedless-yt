use super::support::{synthetic_path, synthetic_video};
use crate::app::playback;
use crate::app::{CancelToken, FeedlessApp, PlaybackState, Screen};
use crate::data::model::validate_video_id;
use crate::platform::storage::{load_preferences, preferences_path};
use eframe::egui;
use std::{
    fs,
    sync::{atomic::Ordering, mpsc},
    time::Duration,
};

#[test]
fn video_ids_reject_url_and_script_injection() {
    assert!(validate_video_id("Abc_-012345").is_ok());
    for id in [
        "",
        "short",
        "Abc_-0123456",
        "abc?x=12345",
        "abcdefghij/",
        "abcdefghij'",
        "abcdefghij\n",
        "ébcdefghij",
    ] {
        assert!(validate_video_id(id).is_err(), "accepted {id:?}");
    }
    let mut app = FeedlessApp::default();
    let mut video = synthetic_video("example");
    video.video_id = "bad?url".into();
    app.open_video(&video, &egui::Context::default());
    assert!(app.playing.is_none());
    assert!(app.error.unwrap().contains("Invalid YouTube video ID"));
}

#[cfg(target_os = "windows")]
#[test]
fn playback_reports_save_at_most_every_30_seconds_and_keep_volume_changes() {
    let directory = synthetic_path("autosave-rule").with_extension("");
    let path = directory.join("state.json");
    let mut app = FeedlessApp {
        state_path: Some(path.clone()),
        playing: Some(synthetic_video("playing")),
        playback: Some(PlaybackState {
            cancel: CancelToken::new(),
            result: None,
            media: None,
            subscriber_count: None,
            fullscreen: false,
            last_progress_save: None,
            progress_anchor: None,
            started_ms: 0,
        }),
        ..Default::default()
    };
    assert!(app.progress_save_due(), "the first report is always due");
    app.apply_playback_report(30, 100, true);
    let state = app.playback.as_ref().unwrap();
    let anchor = state.progress_anchor.unwrap();
    assert_eq!(
        (anchor.position_secs, anchor.duration_secs, anchor.paused),
        (30, 100, false)
    );
    assert!(state.last_progress_save.is_some());
    assert_eq!(app.watch_progress["Abc_-012345"].position_seconds, 30);
    assert!(path.exists(), "a flush point always saves");
    assert!(
        !app.progress_save_due(),
        "the poll path autosaves at most every 30 s"
    );
    app.playback.as_mut().unwrap().last_progress_save =
        Some(std::time::Instant::now() - Duration::from_secs(30));
    assert!(app.progress_save_due());

    app.apply_volume(None);
    assert_eq!(app.preferences.volume, None);
    app.apply_volume(Some(42));
    assert_eq!(app.preferences.volume, Some(42));
    assert_eq!(load_preferences(&app.state_path).unwrap().volume, Some(42));

    let preferences = preferences_path(&app.state_path).unwrap();
    fs::remove_file(&path).unwrap();
    fs::remove_file(preferences).unwrap();
}

#[cfg(target_os = "windows")]
#[test]
fn one_drained_pass_keeps_the_newest_report_of_each_kind() {
    use crate::playback::player::PlayerEvent;
    let events = [
        PlayerEvent::Progress {
            position: 10,
            duration: 100,
            playing: true,
        },
        PlayerEvent::Volume(30),
        PlayerEvent::Fullscreen(true),
        PlayerEvent::Refresh,
        PlayerEvent::Progress {
            position: 20,
            duration: 100,
            playing: false,
        },
        PlayerEvent::Volume(40),
        PlayerEvent::Fullscreen(false),
    ];
    assert_eq!(playback::newest_progress(&events), Some((20, 100, false)));
    assert_eq!(playback::newest_volume(&events), Some(40));
    assert_eq!(playback::newest_fullscreen(&events), Some(false));
    let empty: [PlayerEvent; 0] = [];
    assert_eq!(playback::newest_progress(&empty), None);
    assert_eq!(playback::newest_volume(&empty), None);
    assert_eq!(playback::newest_fullscreen(&empty), None);
}

#[test]
fn replaced_stream_results_cannot_override_the_current_request() {
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        screen: Screen::Feed,
        playing: Some(synthetic_video("playing")),
        playback: Some(PlaybackState {
            cancel: CancelToken::new(),
            result: None,
            media: None,
            subscriber_count: None,
            fullscreen: false,
            last_progress_save: None,
            progress_anchor: None,
            started_ms: 0,
        }),
        ..Default::default()
    };
    let (old_tx, old_rx) = mpsc::channel();
    let (new_tx, new_rx) = mpsc::channel();
    let state = app.playback.as_mut().unwrap();
    let previous_cancel = state.cancel.shared();
    state.result = Some(old_rx);
    state.stop();
    state.cancel = CancelToken::new();
    state.result = Some(new_rx);
    assert!(previous_cancel.load(Ordering::Acquire));
    assert!(old_tx.send(Err("stale".into())).is_err());
    new_tx.send(Err("current".into())).unwrap();
    app.poll_playback(&ctx);
    assert_eq!(app.error.as_deref(), Some("current"));
    assert!(app.playback.as_ref().unwrap().result.is_none());
    assert!(!app
        .playback
        .as_ref()
        .unwrap()
        .cancel
        .shared()
        .load(Ordering::Acquire));
}
