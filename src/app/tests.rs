mod account;
mod cookies;
mod coordination;
mod feed;
mod playback;
mod support;

use crate::app::{feed_shortcuts_enabled, input_has_activity, ActiveJob, FeedlessApp, Page, Work};
use crate::data::preferences::Preferences;
use eframe::egui;

#[test]
fn input_activity_recognizes_pointer_keyboard_wheel_touch_and_text() {
    let pos = egui::pos2(1.0, 2.0);
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
        }],
        vec![egui::Event::Text("x".into())],
    ] {
        assert!(input_has_activity(&events));
    }
    assert!(!input_has_activity(&[]));
    assert!(!input_has_activity(&[egui::Event::WindowFocused(true)]));
}

#[test]
fn f5_waits_until_settings_finish_closing() {
    let mut app = FeedlessApp {
        page: Page::Feed,
        settings_open: true,
        preferences: Preferences {
            cookie_setup_completed: true,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!feed_shortcuts_enabled(app.page, app.popup_visible()));
    app.settings_open = false;
    app.settings_visibility = 0.01;
    assert!(!feed_shortcuts_enabled(app.page, app.popup_visible()));
    app.settings_visibility = 0.0;
    assert!(feed_shortcuts_enabled(app.page, app.popup_visible()));
    app.page = Page::Login;
    assert!(!feed_shortcuts_enabled(app.page, app.popup_visible()));
    app.settings_open = true;
    assert!(!feed_shortcuts_enabled(app.page, app.popup_visible()));
}

fn press_f5(ctx: &egui::Context, app: &mut FeedlessApp) {
    let events = [true, false]
        .map(|pressed| egui::Event::Key {
            key: egui::Key::F5,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .to_vec();
    let _ = ctx.run(
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ctx| app.refresh_shortcut(ctx),
    );
}

#[test]
fn f5_with_the_profile_menu_open_does_not_start_a_refresh() {
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        page: Page::Feed,
        profile_open: true,
        work: Work {
            active: Some(ActiveJob::Subscriptions),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!app.modal_visible());
    assert!(app.popup_visible());
    press_f5(&ctx, &mut app);
    assert!(
        !app.work.feed_refresh,
        "the profile menu blocks F5 like a modal"
    );
    app.profile_open = false;
    press_f5(&ctx, &mut app);
    assert!(app.work.feed_refresh);
}
