use super::support::{playing_state, synthetic_path, synthetic_video};
use crate::app::playback::{self, StreamFailure};
use crate::app::{CancelToken, FeedlessApp, Job, Page};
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
    assert!(app.playing().is_none());
    assert!(app.error.unwrap().contains("Invalid YouTube video ID"));
}

#[cfg(windows)]
#[test]
fn playback_reports_save_at_most_every_30_seconds_and_keep_volume_changes() {
    let directory = synthetic_path("autosave-rule").with_extension("");
    let path = directory.join("state.json");
    let mut app = FeedlessApp {
        state_path: Some(path.clone()),
        page: Page::Player,
        playback: Some(playing_state(synthetic_video("playing"))),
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
    assert_eq!(
        app.workspace.watch_progress["Abc_-012345"].position_seconds,
        30
    );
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

#[cfg(windows)]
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
fn repaint_work_requires_a_pending_job_or_an_open_player() {
    let mut app = FeedlessApp {
        page: Page::Player,
        playback: Some(playing_state(synthetic_video("playing"))),
        ..Default::default()
    };
    assert!(
        !app.playback_work(),
        "a failed or finished page repaints on demand only"
    );
    let cancel = CancelToken::new();
    let (_tx, rx) = mpsc::channel();
    app.playback.as_mut().unwrap().job = Some(Job::new(cancel, rx));
    assert!(app.playback_work(), "a pending job polls for its reply");
    app.playback = None;
    assert!(!app.playback_work());
}

#[test]
fn replaced_stream_results_cannot_override_the_current_request() {
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        page: Page::Player,
        playback: Some(playing_state(synthetic_video("playing"))),
        ..Default::default()
    };
    let (old_tx, old_rx) = mpsc::channel();
    let (new_tx, new_rx) = mpsc::channel();
    let old_cancel = CancelToken::new();
    let previous_cancel = old_cancel.shared();
    let new_cancel = CancelToken::new();
    let current_cancel = new_cancel.shared();
    let state = app.playback.as_mut().unwrap();
    state.job = Some(Job::new(old_cancel, old_rx));
    state.stop();
    state.job = Some(Job::new(new_cancel, new_rx));
    assert!(previous_cancel.load(Ordering::Acquire));
    assert!(old_tx
        .send(Err(StreamFailure::Failed("stale".into())))
        .is_err());
    new_tx
        .send(Err(StreamFailure::Failed("current".into())))
        .unwrap();
    app.poll_playback(&ctx);
    assert_eq!(app.error.as_deref(), Some("current"));
    assert!(app
        .playback
        .as_ref()
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .result
        .is_none());
    assert!(!current_cancel.load(Ordering::Acquire));
}
