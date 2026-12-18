use super::support::{synthetic_path, synthetic_video};
use crate::app::{ActiveJob, FeedlessApp, Page, Work};
use crate::data::preferences::CookieSource;
use crate::platform::storage::load_preferences;
use eframe::egui;
use std::{fs, time::Duration};

#[cfg(windows)]
use crate::app::{CookieStatus, SessionKind};
#[cfg(windows)]
use crate::cookies::cache;
#[cfg(windows)]
use crate::cookies::session::{Cookie, SnapshotError, HOME};

#[cfg(windows)]
const COOKIES: &[u8] =
    b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n";

#[cfg(windows)]
fn youtube_cookie(name: &str) -> Cookie {
    Cookie {
        domain: ".youtube.com".into(),
        path: "/".into(),
        name: name.into(),
        value: "synthetic".into(),
        secure: true,
        http_only: true,
        session: false,
        expires: 0,
    }
}

#[cfg(windows)]
fn wait_for(mut pass: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if pass() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "condition did not settle"
        );
        std::thread::yield_now();
    }
}

#[cfg(windows)]
fn workspace_directory(name: &str) -> std::path::PathBuf {
    let directory = synthetic_path(name).with_extension("");
    fs::create_dir_all(&directory).unwrap();
    directory
}

#[test]
fn cookie_preferences_round_trip_without_entering_the_feed_cache() {
    let directory = synthetic_path("cookies-preference").with_extension("");
    let mut app = FeedlessApp {
        state_path: Some(directory.join("state.json")),
        ..Default::default()
    };
    for source in [
        CookieSource::ConnectedBrowser,
        CookieSource::File(directory.join("external-cookies.txt")),
    ] {
        app.preferences.cookies = source;
        app.save_preferences();
        assert!(app.preference_error.is_none());
        assert_eq!(
            load_preferences(&app.state_path).unwrap().cookies,
            app.preferences.cookies
        );
    }
    let cache = serde_json::to_value(app.local_state()).unwrap();
    assert!(cache.get("cookies").is_none());
    assert!(cache.get("remember_connected_cookies").is_none());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn cookie_check_reports_saved_session_or_not_connected() {
    let directory = workspace_directory("cookie-check");
    let session = directory.join("youtube-cookies.dpapi");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        session_path: Some(session.clone()),
        ..Default::default()
    };
    app.start_cookie_check(&ctx);
    wait_for(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::NotConnected);
    assert!(app.cookies.check_error.is_some());
    assert!(cache::store(&session, COOKIES, None).is_ok());
    app.start_cookie_check(&ctx);
    wait_for(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::SavedSession);
    assert!(app.cookies.check_error.is_none());
    assert!(cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn connect_snapshot_stores_the_dpapi_session_and_marks_connected() {
    let directory = workspace_directory("cookie-connect");
    let session = directory.join("youtube-cookies.dpapi");
    let state = directory.join("state.json");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        state_path: Some(state),
        session_path: Some(session.clone()),
        ..Default::default()
    };
    app.begin_session(SessionKind::Connect, HOME, None);
    assert!(app.session_visible());
    app.session_cookies(Ok(vec![youtube_cookie("SAPISID")]), &ctx);
    wait_for(|| {
        app.poll_session(&ctx);
        app.cookies.session.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::Connected);
    assert!(app.cookies.check_error.is_none());
    assert!(!app.session_visible());
    assert_eq!(app.preferences.cookies, CookieSource::ConnectedBrowser);
    assert_eq!(
        load_preferences(&app.state_path).unwrap().cookies,
        CookieSource::ConnectedBrowser
    );
    assert!(cache::has_valid(&session, None));
    assert!(cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn missing_youtube_sign_in_keeps_the_connect_modal_open() {
    let directory = workspace_directory("cookie-unsigned");
    let session = directory.join("youtube-cookies.dpapi");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        session_path: Some(session.clone()),
        ..Default::default()
    };
    app.begin_session(SessionKind::Connect, HOME, None);
    app.session_cookies(Ok(vec![youtube_cookie("SID")]), &ctx);
    assert!(app.session_visible());
    let state = app.cookies.session.as_ref().unwrap();
    assert!(state.error.is_some());
    assert!(state.store.is_none());
    assert!(!cache::has_valid(&session, None));
    app.cancel_session(&ctx);
    assert!(!app.session_visible());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn cancelling_connect_rechecks_the_cache() {
    let directory = workspace_directory("cookie-cancel");
    let session = directory.join("youtube-cookies.dpapi");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        session_path: Some(session),
        ..Default::default()
    };
    app.begin_session(SessionKind::Connect, HOME, None);
    app.cancel_session(&ctx);
    assert!(!app.session_visible());
    wait_for(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::NotConnected);
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn hidden_refresh_updates_the_session_and_status() {
    let directory = workspace_directory("cookie-refresh");
    let profile = directory.join("web-session");
    fs::create_dir_all(&profile).unwrap();
    let session = profile.join("youtube-cookies.dpapi");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        session_path: Some(session.clone()),
        preferences: crate::data::preferences::Preferences {
            cookies: CookieSource::ConnectedBrowser,
            ..Default::default()
        },
        ..Default::default()
    };
    app.reload_cookie_status(&ctx);
    assert_eq!(app.cookies.status, CookieStatus::Checking);
    assert_eq!(
        app.cookies.session.as_ref().map(|session| session.kind),
        Some(SessionKind::Refresh)
    );
    app.session_cookies(Ok(vec![youtube_cookie("SAPISID")]), &ctx);
    wait_for(|| {
        app.poll_session(&ctx);
        app.cookies.session.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::Connected);
    assert!(cache::has_valid(&session, None));
    assert!(cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn failed_hidden_refresh_falls_back_to_the_cached_session() {
    let directory = workspace_directory("cookie-refresh-fallback");
    let profile = directory.join("web-session");
    fs::create_dir_all(&profile).unwrap();
    let session = profile.join("youtube-cookies.dpapi");
    assert!(cache::store(&session, COOKIES, None).is_ok());
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        session_path: Some(session.clone()),
        preferences: crate::data::preferences::Preferences {
            cookies: CookieSource::ConnectedBrowser,
            ..Default::default()
        },
        ..Default::default()
    };
    app.reload_cookie_status(&ctx);
    assert_eq!(
        app.cookies.session.as_ref().map(|session| session.kind),
        Some(SessionKind::Refresh)
    );
    app.session_cookies(Err(SnapshotError::SignInRequired), &ctx);
    assert!(app.cookies.session.is_none());
    wait_for(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, CookieStatus::SavedSession);
    assert!(cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn playback_session_request_falls_back_from_hidden_snapshot_to_connect() {
    let directory = workspace_directory("cookie-playback");
    let profile = directory.join("web-session");
    fs::create_dir_all(&profile).unwrap();
    let session = profile.join("youtube-cookies.dpapi");
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        page: Page::Player,
        playback: Some(super::support::playing_state(synthetic_video("playing"))),
        session_path: Some(session.clone()),
        ..Default::default()
    };
    app.request_playback_session(&ctx);
    assert_eq!(
        app.cookies.session.as_ref().map(|session| session.kind),
        Some(SessionKind::Playback)
    );
    app.session_cookies(Ok(vec![youtube_cookie("SID")]), &ctx);
    let state = app.cookies.session.as_ref().unwrap();
    assert_eq!(state.kind, SessionKind::Connect);
    assert!(state.pending_video.is_some());
    assert!(app.session_visible());
    assert!(!cache::has_valid(&session, None));
    app.cookies.session = None;
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn failed_in_app_login_closes_the_sign_in_session() {
    let mut app = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Login),
            ..Default::default()
        },
        ..Default::default()
    };
    app.begin_session(SessionKind::Login, "https://accounts.google.com/", None);
    assert!(app.session_visible());
    app.handle_logged_in(
        Err("synthetic login failure".into()),
        &egui::Context::default(),
    );
    assert!(!app.session_visible());
    assert_eq!(app.error.as_deref(), Some("synthetic login failure"));
}
