use super::support::{
    settings_app, synthetic_login_failure, synthetic_path, synthetic_subscription_failure,
    synthetic_video,
};
use crate::app::{
    ActiveJob, CancelToken, Event, FeedOwnerHandle, FeedlessApp, LogoutOutcome, PlaybackState,
    Screen,
};
use crate::data::model::{Profile, Subscription};
use crate::feed::auth::{OAuthClient, Session};
use crate::platform::storage::{load_state, preferences_path};
use eframe::egui;
use std::{
    collections::HashSet,
    fs,
    sync::{atomic::Ordering, mpsc, Arc},
    time::Duration,
};

#[test]
fn opening_settings_refreshes_once_per_open_and_resumes_interrupted_feed_on_failure() {
    let ctx = egui::Context::default();
    for signed_in in [false, true] {
        for refreshing in [false, true] {
            let mut app = FeedlessApp {
                client: Some(OAuthClient {
                    client_id: "synthetic-client".into(),
                    client_secret: "synthetic-secret".into(),
                }),
                session: signed_in.then(|| Session::new("synthetic-session".into())),
                selected_channels: HashSet::from(["invalid/channel".into()]),
                videos: vec![synthetic_video("cached")],
                active_job: refreshing.then_some(ActiveJob::Feed),
                feed_owner: refreshing.then(FeedOwnerHandle::new),
                subscription_worker: Some(Arc::new(synthetic_subscription_failure)),
                login_worker: Some(Arc::new(synthetic_login_failure)),
                ..Default::default()
            };
            let cancelled = app.feed_owner.as_ref().map(FeedOwnerHandle::cancellation);
            let import = Some(if signed_in {
                ActiveJob::Subscriptions
            } else {
                ActiveJob::Login
            });
            app.open_settings(&ctx);
            app.open_settings(&ctx);
            assert!(app.settings_open);
            assert_eq!(app.active_job, import);
            assert_eq!(app.pending_feed_refresh, refreshing);
            assert_eq!(app.videos[0].title, "cached");
            if let Some(cancelled) = cancelled {
                assert!(cancelled.load(Ordering::Relaxed));
            }
            app.poll_events(&ctx);
            let job = refreshing.then_some(ActiveJob::Feed);
            assert_eq!(app.active_job, job);
            assert!(!app.pending_feed_refresh);
            assert!(app.error.as_deref().unwrap().contains("synthetic"));
            assert_eq!(app.videos[0].title, "cached");
            app.open_settings(&ctx);
            assert_eq!(app.active_job, job);
            app.close_settings(&ctx);
            let owner = app.feed_owner.as_ref().unwrap().cancellation();
            app.close_settings(&ctx);
            assert!(app.owns_feed(&owner));
            app.open_settings(&ctx);
            assert_eq!(app.active_job, import);
            assert!(app.pending_feed_refresh);
            assert!(owner.load(Ordering::Relaxed));
        }
    }
}

#[test]
fn opening_settings_preserves_login_import_and_logout_receivers() {
    let ctx = egui::Context::default();
    for job in [
        ActiveJob::Login,
        ActiveJob::Subscriptions,
        ActiveJob::Logout,
    ] {
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            client: Some(OAuthClient {
                client_id: "synthetic-client".into(),
                client_secret: "synthetic-secret".into(),
            }),
            session: Some(Session::new("synthetic-session".into())),
            active_job: Some(job),
            event_rx: Some(rx),
            pending_feed_refresh: true,
            profile_open: true,
            playing: Some(synthetic_video("playing")),
            subscription_worker: Some(Arc::new(synthetic_subscription_failure)),
            login_worker: Some(Arc::new(synthetic_login_failure)),
            ..Default::default()
        };
        app.open_settings(&ctx);
        app.open_settings(&ctx);
        assert_eq!(app.settings_open, job != ActiveJob::Logout);
        assert_eq!(app.profile_open, job == ActiveJob::Logout);
        assert!(
            app.playing.is_some(),
            "settings overlays, never closes, playback"
        );
        assert_eq!(app.active_job, Some(job));
        assert!(app.pending_feed_refresh);
        tx.send(Event::Subscriptions(Err("original receiver".into())))
            .expect("opening settings must preserve active work");
        assert!(matches!(
            app.event_rx.as_ref().unwrap().try_recv().unwrap(),
            Event::Subscriptions(Err(message)) if message == "original receiver"
        ));
        assert!(app.event_rx.as_ref().unwrap().try_recv().is_err());
    }
}

#[test]
fn closing_settings_during_login_retains_refresh_through_login_failure() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        settings_open: true,
        active_job: Some(ActiveJob::Login),
        event_rx: Some(rx),
        selected_channels: HashSet::from(["invalid/channel".into()]),
        ..Default::default()
    };
    app.close_settings(&ctx);
    assert!(!app.settings_open);
    assert!(app.pending_feed_refresh);
    assert_eq!(app.active_job, Some(ActiveJob::Login));
    tx.send(Event::LoggedIn(Err("synthetic login failure".into())))
        .unwrap();
    app.poll_events(&ctx);
    assert!(!app.pending_feed_refresh);
    assert_eq!(app.active_job, Some(ActiveJob::Feed));
    assert_eq!(app.error.as_deref(), Some("synthetic login failure"));
    let refresh = app.feed_owner.as_ref().unwrap().cancellation();
    app.close_settings(&ctx);
    assert!(app.owns_feed(&refresh));
}

#[test]
fn close_settings_saves_only_once() {
    let ctx = egui::Context::default();
    let path = synthetic_path("close-settings");
    let mut app = FeedlessApp {
        settings_open: true,
        state_path: Some(path.clone()),
        ..Default::default()
    };
    app.close_settings(&ctx);
    assert!(!app.settings_open);
    assert!(load_state(&Some(path.clone()))
        .unwrap()
        .selected_channels
        .is_empty());
    fs::remove_file(&path).unwrap();
    app.close_settings(&ctx);
    assert!(!path.exists());
}

#[test]
fn settings_row_changes_and_close_refresh_after_import_using_latest_selection() {
    for success in [false, true] {
        for empty in [false, true] {
            let ctx = egui::Context::default();
            let path = synthetic_path("pending-feed");
            let (tx, rx) = mpsc::channel();
            let old_owner = FeedOwnerHandle::new();
            let old_cancelled = old_owner.cancellation();
            let mut app = FeedlessApp {
                settings_open: true,
                active_job: Some(ActiveJob::Subscriptions),
                event_rx: Some(rx),
                feed_owner: Some(old_owner),
                selected_channels: HashSet::from(["invalid/old".into()]),
                videos: vec![synthetic_video("old feed")],
                state_path: Some(path.clone()),
                ..Default::default()
            };
            app.move_settings_channel("invalid/old".into(), true);
            if !empty {
                app.move_settings_channel("invalid/latest".into(), false);
            }
            assert!(app.pending_feed_refresh);
            assert!(old_cancelled.load(Ordering::Relaxed));
            assert_eq!(app.active_job, Some(ActiveJob::Subscriptions));
            app.close_settings(&ctx);
            app.close_settings(&ctx);
            assert!(!app.settings_open);
            assert!(app.pending_feed_refresh);
            let result = if success {
                Ok(vec![Subscription {
                    channel_id: "invalid/latest".into(),
                    title: "Latest".into(),
                    description: String::new(),
                    thumbnail_url: None,
                }])
            } else {
                Err("synthetic import failure".into())
            };
            tx.send(Event::Subscriptions(result))
                .expect("refresh must preserve the import receiver");
            app.poll_events(&ctx);
            assert!(!app.pending_feed_refresh);
            if empty {
                assert!(!app.busy());
                assert!(app.videos.is_empty());
                let saved = load_state(&Some(path.clone())).unwrap();
                assert!(saved.selected_channels.is_empty());
                assert!(saved.videos.is_empty());
                assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
                assert_eq!(app.error.is_some(), !success);
            } else {
                assert_eq!(app.active_job, Some(ActiveJob::Feed));
                assert!(tx.send(Event::Subscriptions(Err("late".into()))).is_err());
                let owner = app.feed_owner.as_ref().unwrap().cancellation();
                app.load_feed(&ctx);
                assert!(app.owns_feed(&owner));
                let rx = app.event_rx.as_ref().unwrap();
                let Event::Feed {
                    owner: received,
                    result,
                } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
                else {
                    panic!("expected one feed launch")
                };
                assert!(Arc::ptr_eq(&owner, &received));
                let (feed, selected) = result.unwrap();
                assert_eq!(selected, ["invalid/latest"]);
                assert_eq!((feed.successful_channels, feed.failed_channels), (0, 1));
                assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
            }
            if path.exists() {
                fs::remove_file(path).unwrap();
            }
        }
    }
}

#[test]
fn row_changes_during_import_request_feed_even_if_settings_stay_open() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let mut app = settings_app(3);
    app.active_job = Some(ActiveJob::Subscriptions);
    app.event_rx = Some(rx);
    app.move_settings_channel("channel-0".into(), true);
    app.move_settings_channel("channel-2".into(), true);
    tx.send(Event::Subscriptions(Err("synthetic import failure".into())))
        .unwrap();
    app.poll_events(&ctx);
    assert!(app.settings_open);
    assert!(app.selected_channels.is_empty());
    assert!(app.videos.is_empty());
    assert!(!app.pending_feed_refresh);
    assert!(!app.busy());
    assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
    assert_eq!(app.error.as_deref(), Some("synthetic import failure"));
}

#[test]
fn in_main_playback_persists_and_settings_opens_over_it() {
    let ctx = egui::Context::default();
    let directory = synthetic_path("in-main-playback").with_extension("");
    let path = directory.join("state.json");
    let mut app = FeedlessApp {
        screen: Screen::Feed,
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
    app.persist_cache();
    assert!(path.exists());
    app.save_preferences();
    assert!(app.preference_error.is_none());
    assert!(preferences_path(&app.state_path).unwrap().exists());
    app.open_settings(&ctx);
    assert!(app.settings_open);
    assert!(
        app.playback.is_some() && app.playing.is_some(),
        "settings must overlay the player, not close it"
    );
    assert!(app.client.is_none());
    let preferences = preferences_path(&app.state_path).unwrap();
    fs::remove_file(&path).unwrap();
    fs::remove_file(preferences).unwrap();
}

#[test]
fn settings_preserves_player_state_and_logout_clears_it() {
    let mut app = FeedlessApp {
        playing: Some(synthetic_video("example")),
        ..Default::default()
    };
    app.open_settings(&egui::Context::default());
    assert!(app.settings_open);
    assert!(app.playing.is_some(), "settings must overlay the player");
    let (tx, rx) = mpsc::channel();
    app.playing = Some(synthetic_video("example"));
    app.profile = Profile {
        name: "Example Channel".into(),
        photo_url: Some("https://example.com/avatar.png".into()),
    };
    app.event_rx = Some(rx);
    tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
    app.poll_events(&egui::Context::default());
    assert!(app.playing.is_none());
    assert!(!app.settings_open);
    assert!(app.profile.photo_url.is_none());
    assert_eq!(app.profile.name, "YouTube");
}
