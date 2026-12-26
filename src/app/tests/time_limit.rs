use super::support::synthetic_path;
use crate::app::FeedlessApp;
use crate::platform::storage::load_preferences;
use eframe::egui;
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
fn time_limit_starts_on_first_update_and_schedules_until_threshold() {
    let directory = synthetic_path("time-limit-schedule").with_extension("");
    let path = directory.join("state.json");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        state_path: Some(path.clone()),
        ..Default::default()
    };
    assert!(app.time_limit.started_at.is_none());
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(app.time_limit.started_at.is_some());
    assert!(!app.modal_visible());
    app.set_time_limit(Some(30));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(30)
    );
    app.time_limit.started_at = Some(Instant::now() - Duration::from_secs(20 * 60));
    let output = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(!app.time_limit.reminder_open);
    assert!(!app.time_limit.reminded);
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(delay > Duration::from_secs(9 * 60), "delay {delay:?}");
    assert!(delay <= Duration::from_secs(10 * 60), "delay {delay:?}");
    app.time_limit.started_at = Some(Instant::now() - Duration::from_secs(30 * 60));
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(app.time_limit.reminded);
    assert!(app.time_limit.reminder_open);
    assert!(app.modal_visible());
    assert!(app.popup_visible());
    app.dismiss_time_limit();
    assert!(!app.time_limit.reminder_open);
    assert!(app.time_limit.reminded);
    assert!(!app.modal_visible());
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(
        !app.time_limit.reminder_open,
        "dismissing keeps the session reminded"
    );
    let mut restored = FeedlessApp {
        state_path: Some(path),
        ..Default::default()
    };
    restored.restore_preferences(&ctx);
    assert_eq!(restored.preferences.time_limit_minutes, Some(30));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn time_limit_clamps_disables_and_rearms_after_changes() {
    let directory = synthetic_path("time-limit-changes").with_extension("");
    let path = directory.join("state.json");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        state_path: Some(path),
        ..Default::default()
    };
    app.set_time_limit(Some(0));
    assert_eq!(app.preferences.time_limit_minutes, Some(1));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(1)
    );
    app.set_time_limit(Some(9999));
    assert_eq!(app.preferences.time_limit_minutes, Some(1440));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(1440)
    );
    app.set_time_limit(Some(30));
    app.time_limit.started_at = Some(Instant::now() - Duration::from_secs(31 * 60));
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(app.time_limit.reminder_open && app.time_limit.reminded);
    app.set_time_limit(None);
    assert_eq!(app.preferences.time_limit_minutes, None);
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        None
    );
    assert!(!app.time_limit.reminder_open);
    assert!(!app.time_limit.reminded);
    assert!(!app.modal_visible());
    app.set_time_limit(Some(30));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(30)
    );
    assert!(!app.time_limit.reminded);
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(app.time_limit.reminder_open && app.time_limit.reminded);
    app.dismiss_time_limit();
    app.set_time_limit(Some(60));
    assert!(!app.time_limit.reminded);
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(!app.time_limit.reminder_open && !app.time_limit.reminded);
    app.time_limit.started_at = Some(Instant::now() - Duration::from_secs(61 * 60));
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.poll_time_limit(ctx));
    assert!(app.time_limit.reminder_open && app.time_limit.reminded);
    app.reset_preferences(&ctx);
    assert_eq!(app.preferences.time_limit_minutes, None);
    assert!(!app.time_limit.reminder_open);
    assert!(!app.time_limit.reminded);
    assert!(!app.modal_visible());
    let _ = fs::remove_dir_all(directory);
}
