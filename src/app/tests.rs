mod account;
mod cookies;
mod coordination;
mod feed;
mod playback;
mod support;

use crate::app::{feed_shortcuts_enabled, input_has_activity, FeedlessApp, Screen};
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
        screen: Screen::Feed,
        settings_open: true,
        preferences: Preferences {
            cookie_setup_completed: true,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!feed_shortcuts_enabled(app.screen, app.modal_visible()));
    app.settings_open = false;
    app.settings_visibility = 0.01;
    assert!(!feed_shortcuts_enabled(app.screen, app.modal_visible()));
    app.settings_visibility = 0.0;
    assert!(feed_shortcuts_enabled(app.screen, app.modal_visible()));
    app.screen = Screen::Login;
    assert!(!feed_shortcuts_enabled(app.screen, app.modal_visible()));
    app.settings_open = true;
    assert!(!feed_shortcuts_enabled(app.screen, app.modal_visible()));
}
