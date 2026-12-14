use super::support::synthetic_path;
use crate::app::{ActiveJob, CancelToken, CookieSetup, CookieState, FeedlessApp, Work};
use crate::data::preferences::Preferences;
use crate::platform::storage::{load_preferences, preferences_path};
use std::{
    fs,
    sync::{atomic::Ordering, mpsc},
};

#[test]
fn cookie_preferences_round_trip_without_entering_the_feed_cache() {
    let directory = synthetic_path("cookies-preference").with_extension("");
    let mut app = FeedlessApp {
        state_path: Some(directory.join("state.json")),
        ..Default::default()
    };
    app.preferences.cookie_setup_completed = true;
    for source in [
        crate::data::preferences::CookieSource::ConnectedBrowser,
        crate::data::preferences::CookieSource::File(directory.join("external-cookies.txt")),
    ] {
        app.preferences.cookies = source;
        app.save_preferences();
        assert!(app.preference_error.is_none());
        assert_eq!(
            load_preferences(&app.state_path).unwrap().cookies,
            app.preferences.cookies
        );
        assert!(
            load_preferences(&app.state_path)
                .unwrap()
                .cookie_setup_completed
        );
    }
    let cache = serde_json::to_value(app.local_state()).unwrap();
    assert!(cache.get("cookies").is_none());
    assert!(cache.get("remember_connected_cookies").is_none());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn cookie_setup_result_is_independent_of_feed_work_and_cancelled_on_drop() {
    let directory = synthetic_path("cookie-setup").with_extension("");
    let (tx, result) = mpsc::channel();
    let cancel = CancelToken::new();
    let flag = cancel.shared();
    let mut app = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        state_path: Some(directory.join("state.json")),
        preferences: Preferences {
            cookies: crate::data::preferences::CookieSource::Edge,
            ..Default::default()
        },
        cookies: CookieState {
            setup: Some(CookieSetup::new(cancel, result)),
            ..Default::default()
        },
        ..Default::default()
    };
    app.save_preferences();
    app.poll_cookie_setup();
    assert!(app.cookies.setup.is_some());
    assert_eq!(
        app.preferences.cookies,
        crate::data::preferences::CookieSource::Edge
    );
    tx.send(Ok(
        "Load the connector from the opened folder in edge://extensions, then retry playback."
            .into(),
    ))
    .unwrap();
    app.poll_cookie_setup();
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    assert!(app.cookies.setup.is_none());
    assert!(app
        .notice
        .as_deref()
        .unwrap()
        .starts_with("Load the connector"));
    assert!(flag.load(Ordering::Acquire));
    assert_eq!(
        app.preferences.cookies,
        crate::data::preferences::CookieSource::ConnectedBrowser
    );
    assert!(app.preference_error.is_none());
    assert_eq!(
        load_preferences(&app.state_path).unwrap().cookies,
        app.preferences.cookies
    );

    app.preferences.cookies = crate::data::preferences::CookieSource::Edge;
    app.save_preferences();
    let saved = fs::read(preferences_path(&app.state_path).unwrap()).unwrap();
    let (tx, result) = mpsc::channel();
    app.cookies.setup = Some(CookieSetup::new(CancelToken::new(), result));
    tx.send(Err("synthetic setup failure".into())).unwrap();
    app.poll_cookie_setup();
    assert_eq!(app.error.as_deref(), Some("synthetic setup failure"));
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    assert_eq!(
        app.preferences.cookies,
        crate::data::preferences::CookieSource::Edge
    );
    assert_eq!(
        fs::read(preferences_path(&app.state_path).unwrap()).unwrap(),
        saved
    );

    let (tx, result) = mpsc::channel();
    let cancel = CancelToken::new();
    let flag = cancel.shared();
    app.cookies.setup = Some(CookieSetup::new(cancel, result));
    flag.store(true, Ordering::Release);
    tx.send(Ok("synthetic late success".into())).unwrap();
    app.poll_cookie_setup();
    assert!(app.cookies.setup.is_none());
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    assert_eq!(
        app.preferences.cookies,
        crate::data::preferences::CookieSource::Edge
    );
    assert_eq!(
        fs::read(preferences_path(&app.state_path).unwrap()).unwrap(),
        saved
    );
    assert!(!app
        .notice
        .as_deref()
        .unwrap()
        .contains("synthetic late success"));
    fs::remove_dir_all(directory).unwrap();
}
