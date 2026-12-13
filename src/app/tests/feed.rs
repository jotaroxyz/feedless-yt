use super::support::{synthetic_path, synthetic_video};
use crate::app::feed::{run_metadata_operation, spawn_feed};
use crate::app::{ActiveJob, Event, FeedOwnerHandle, FeedlessApp, LogoutOutcome, Screen};
use crate::data::model::{
    merge_video_metadata, same_selection, LocalState, Subscription, VideoMetadata,
};
use crate::feed::auth::{OAuthClient, Session};
use crate::feed::rss;
use crate::platform::storage::load_state;
use eframe::egui;
use std::{
    collections::HashSet,
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[test]
fn cancelling_feed_releases_only_a_feed_job() {
    for job in [
        None,
        Some(ActiveJob::Login),
        Some(ActiveJob::Subscriptions),
        Some(ActiveJob::Feed),
        Some(ActiveJob::Logout),
    ] {
        for has_owner in [false, true] {
            let mut app = FeedlessApp {
                active_job: job,
                feed_owner: has_owner.then(FeedOwnerHandle::new),
                ..Default::default()
            };
            let cancelled = app.feed_owner.as_ref().map(FeedOwnerHandle::cancellation);
            app.cancel_feed();
            assert!(app.feed_owner.is_none());
            assert_eq!(app.active_job, job.filter(|job| *job != ActiveJob::Feed));
            if let Some(cancelled) = cancelled {
                assert!(cancelled.load(Ordering::Relaxed));
            }
        }
    }
}

#[test]
fn failed_import_without_feed_demand_releases_job_and_keeps_cached_feed() {
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        active_job: Some(ActiveJob::Subscriptions),
        event_rx: Some(rx),
        selected_channels: HashSet::from(["invalid/channel".into()]),
        videos: vec![synthetic_video("cached")],
        ..Default::default()
    };
    tx.send(Event::Subscriptions(Err("import failed".into())))
        .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(!app.busy());
    assert!(!app.pending_feed_refresh);
    assert!(app.feed_owner.is_none());
    assert_eq!(app.videos[0].title, "cached");
    assert_eq!(app.error.as_deref(), Some("import failed"));
    assert!(app.event_rx.as_ref().unwrap().try_recv().is_err());
}

#[test]
fn successful_import_refreshes_once_without_pending_demand() {
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        active_job: Some(ActiveJob::Subscriptions),
        event_rx: Some(rx),
        selected_channels: HashSet::from(["invalid/channel".into()]),
        ..Default::default()
    };
    tx.send(Event::Subscriptions(Ok(vec![Subscription {
        channel_id: "invalid/channel".into(),
        title: "Channel".into(),
        description: String::new(),
        thumbnail_url: None,
    }])))
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.active_job, Some(ActiveJob::Feed));
    assert!(!app.pending_feed_refresh);
    assert!(tx.send(Event::Subscriptions(Err("late".into()))).is_err());
    let rx = app.event_rx.as_ref().unwrap();
    let Event::Feed { owner, result } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("expected feed")
    };
    assert!(app.owns_feed(&owner));
    assert_eq!(result.unwrap().1, ["invalid/channel"]);
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
}

#[test]
fn cached_feed_restores_legacy_selections_without_auth_or_catalog() {
    let state: LocalState =
        serde_json::from_str(r#"{"selected_channels":["legacy-channel"]}"#).unwrap();
    let mut app = FeedlessApp::default();
    app.restore_state(state);
    assert!(app.selected_channels.contains("legacy-channel"));
    assert!(!app.subscriptions_imported);
    assert!(app.subscriptions.is_empty());
    assert!(app.session.is_none());
    assert_eq!(app.screen, Screen::Feed);
}

#[test]
fn rss_refresh_preserves_cached_metadata_without_enrichment() {
    let path = synthetic_path("rss-metadata");
    let mut cached = synthetic_video("cached title");
    cached.duration = Some(123);
    cached.view_count = Some(456);
    let mut refreshed = synthetic_video("fresh RSS title");
    refreshed.published_at += chrono::Duration::days(1);
    let published_at = refreshed.published_at;
    let mut new_video = synthetic_video("new upload");
    new_video.video_id = "Xyz_-012345".into();
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        selected_channels: HashSet::from(["channel-a".into()]),
        videos: vec![cached],
        event_rx: Some(rx),
        feed_owner: Some(owner),
        state_path: Some(path.clone()),
        active_job: Some(ActiveJob::Feed),
        ..Default::default()
    };
    tx.send(Event::Feed {
        owner: cancellation,
        result: Ok((
            rss::FeedResult {
                videos: vec![refreshed, new_video],
                successful_channels: 1,
                failed_channels: 0,
            },
            vec!["channel-a".into()],
        )),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(app.error.is_none());
    let saved = load_state(&Some(path.clone())).unwrap();
    for videos in [&app.videos, &saved.videos] {
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].duration, Some(123));
        assert_eq!(videos[0].view_count, Some(456));
        assert_eq!(videos[0].title, "fresh RSS title");
        assert_eq!(videos[0].published_at, published_at);
        assert_eq!(videos[1].video_id, "Xyz_-012345");
        assert_eq!(videos[1].duration, None);
        assert_eq!(videos[1].view_count, None);
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn failed_feed_keeps_cached_videos_and_stale_metadata_is_ignored() {
    let (tx, rx) = mpsc::channel();
    let video = synthetic_video("previous");
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let mut app = FeedlessApp {
        selected_channels: HashSet::from(["channel-a".into()]),
        videos: vec![video],
        event_rx: Some(rx),
        active_job: Some(ActiveJob::Feed),
        feed_owner: Some(owner),
        ..Default::default()
    };
    tx.send(Event::Feed {
        owner: cancellation,
        result: Ok((
            rss::FeedResult {
                videos: Vec::new(),
                successful_channels: 0,
                failed_channels: 1,
            },
            vec!["channel-a".into()],
        )),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.videos[0].title, "previous");
    assert!(app.notice.is_none());

    merge_video_metadata(
        &mut app.videos,
        vec![VideoMetadata {
            video_id: "stale-video".into(),
            duration: Some(30),
            view_count: Some(100),
        }],
    );
    assert_eq!(app.videos[0].duration, None);
    assert!(!same_selection(
        &app.selected_channels,
        &["another-channel".into()]
    ));
}

#[test]
fn empty_and_pre_cancelled_metadata_skip_token_and_requests() {
    let gate = Mutex::new(());
    let token_calls = AtomicBool::new(false);
    let cancelled = AtomicBool::new(false);
    assert!(run_metadata_operation(
        &[],
        &cancelled,
        &gate,
        || {
            token_calls.store(true, Ordering::Relaxed);
            Ok("access".into())
        },
        |_, _, _| panic!("empty feed must skip metadata requests"),
    )
    .unwrap()
    .is_empty());
    assert!(!token_calls.load(Ordering::Relaxed));

    cancelled.store(true, Ordering::Relaxed);
    assert!(run_metadata_operation(
        &[synthetic_video("cancelled")],
        &cancelled,
        &gate,
        || {
            token_calls.store(true, Ordering::Relaxed);
            Ok("access".into())
        },
        |_, _, _| panic!("cancelled feed must skip metadata requests"),
    )
    .is_err());
    assert!(!token_calls.load(Ordering::Relaxed));
}

#[test]
fn metadata_gate_serializes_token_acquisition_and_enrichment() {
    let gate = Arc::new(Mutex::new(()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let first_gate = gate.clone();
    let first_probe = gate.clone();
    let first = thread::spawn(move || {
        let cancelled = AtomicBool::new(false);
        run_metadata_operation(
            &[synthetic_video("first")],
            &cancelled,
            &first_gate,
            || {
                assert!(matches!(
                    first_probe.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                started_tx.send("first token").unwrap();
                Ok("access".into())
            },
            |_, _, _| {
                assert!(matches!(
                    first_probe.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                started_tx.send("first request").unwrap();
                release_rx.recv().unwrap();
                Ok(Vec::new())
            },
        )
    });
    assert_eq!(started_rx.recv().unwrap(), "first token");
    assert_eq!(started_rx.recv().unwrap(), "first request");

    let second_gate = gate.clone();
    let second_probe = gate.clone();
    let (second_tx, second_rx) = mpsc::channel();
    let second = thread::spawn(move || {
        let cancelled = AtomicBool::new(false);
        run_metadata_operation(
            &[synthetic_video("second")],
            &cancelled,
            &second_gate,
            || {
                assert!(matches!(
                    second_probe.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                second_tx.send("second token").unwrap();
                Ok("access".into())
            },
            |_, _, _| {
                assert!(matches!(
                    second_probe.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                second_tx.send("second request").unwrap();
                Ok(Vec::new())
            },
        )
    });
    assert!(matches!(
        gate.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    ));
    release_tx.send(()).unwrap();
    assert_eq!(second_rx.recv().unwrap(), "second token");
    assert_eq!(second_rx.recv().unwrap(), "second request");
    first.join().unwrap().unwrap();
    second.join().unwrap().unwrap();
}

#[test]
fn cancelled_metadata_waiter_rechecks_after_gate_acquisition() {
    let gate = Arc::new(Mutex::new(()));
    let guard = gate.lock().unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(AtomicBool::new(false));
    let worker_gate = gate.clone();
    let worker_cancelled = cancelled.clone();
    let worker_entered = entered.clone();
    let (started_tx, started_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        started_tx.send(()).unwrap();
        run_metadata_operation(
            &[synthetic_video("waiting")],
            &worker_cancelled,
            &worker_gate,
            || {
                worker_entered.store(true, Ordering::Relaxed);
                Ok("access".into())
            },
            |_, _, _| Ok(Vec::new()),
        )
    });
    started_rx.recv().unwrap();
    cancelled.store(true, Ordering::Relaxed);
    drop(guard);
    assert!(worker.join().unwrap().is_err());
    assert!(!entered.load(Ordering::Relaxed));
}

#[test]
fn rss_worker_does_not_wait_for_its_metadata_gate() {
    let gate = Arc::new(Mutex::new(()));
    let guard = gate.lock().unwrap();
    let (tx, rx) = mpsc::channel();
    let owner = Arc::new(AtomicBool::new(false));
    // invalid channel IDs exercise the RSS worker without any HTTP requests.
    spawn_feed(
        Some(OAuthClient {
            client_id: "unused-client".into(),
            client_secret: "unused-secret".into(),
        }),
        Some(Session::new("unused-refresh".into())),
        vec!["invalid/channel".into()],
        owner.clone(),
        gate.clone(),
        tx,
        egui::Context::default(),
    );
    let event = rx.recv_timeout(Duration::from_secs(5));
    drop(guard);
    let Event::Feed { result, .. } = event.unwrap() else {
        panic!("RSS result must precede metadata");
    };
    let (feed, selected) = result.unwrap();
    assert_eq!(selected, ["invalid/channel"]);
    assert_eq!(feed.successful_channels, 0);
    assert_eq!(feed.failed_channels, 1);
    assert!(!owner.load(Ordering::Relaxed));
}

#[test]
fn dropping_app_cancels_metadata_and_disconnects_receiver() {
    let (tx, rx) = mpsc::channel();
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let app = FeedlessApp {
        event_rx: Some(rx),
        feed_owner: Some(owner),
        ..Default::default()
    };
    assert!(!cancellation.load(Ordering::Relaxed));
    drop(app);
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(tx.send(Event::LoggedOut(LogoutOutcome::default())).is_err());
}

#[test]
fn empty_selection_cancels_metadata_and_clears_cached_feed() {
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let mut app = FeedlessApp {
        feed_owner: Some(owner),
        videos: vec![synthetic_video("previous")],
        ..Default::default()
    };
    app.load_feed(&egui::Context::default());
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(app.feed_owner.is_none());
    assert!(app.videos.is_empty());
    assert!(!app.busy());
}

#[test]
fn stale_same_selection_feed_and_enrichment_events_are_ignored_after_a_to_b_to_a() {
    let (tx, rx) = mpsc::channel();
    let old_owner = FeedOwnerHandle::new();
    let old_cancellation = old_owner.cancellation();
    let mut app = FeedlessApp {
        selected_channels: HashSet::from(["channel-a".into()]),
        videos: vec![synthetic_video("preserved")],
        event_rx: Some(rx),
        feed_owner: Some(old_owner),
        active_job: Some(ActiveJob::Feed),
        ..Default::default()
    };
    app.selected_channels = HashSet::from(["channel-b".into()]);
    app.cancel_feed();
    app.selected_channels = HashSet::from(["channel-a".into()]);
    let current_owner = FeedOwnerHandle::new();
    let current_cancellation = current_owner.cancellation();
    app.feed_owner = Some(current_owner);
    app.active_job = Some(ActiveJob::Feed);

    tx.send(Event::Feed {
        owner: current_cancellation.clone(),
        result: Ok((
            rss::FeedResult {
                videos: vec![synthetic_video("current feed")],
                successful_channels: 1,
                failed_channels: 0,
            },
            vec!["channel-a".into()],
        )),
    })
    .unwrap();
    tx.send(Event::Enriched {
        owner: current_cancellation,
        selected: vec!["channel-a".into()],
        videos: vec![VideoMetadata {
            video_id: "Abc_-012345".into(),
            duration: Some(30),
            view_count: Some(40),
        }],
    })
    .unwrap();
    tx.send(Event::Feed {
        owner: old_cancellation.clone(),
        result: Err("stale feed error".into()),
    })
    .unwrap();
    tx.send(Event::Enriched {
        owner: old_cancellation,
        selected: vec!["channel-a".into()],
        videos: vec![VideoMetadata {
            video_id: "Abc_-012345".into(),
            duration: Some(10),
            view_count: Some(20),
        }],
    })
    .unwrap();

    app.poll_events(&egui::Context::default());
    assert_eq!(app.videos[0].title, "current feed");
    assert_eq!(app.videos[0].duration, Some(30));
    assert_eq!(app.videos[0].view_count, Some(40));
    assert_eq!(app.error, None);
    assert!(!app.busy());
}

#[test]
fn subscription_pruning_cancels_feed_and_clears_removed_channel_videos() {
    let (tx, rx) = mpsc::channel();
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let mut app = FeedlessApp {
        subscriptions: vec![Subscription {
            channel_id: "channel-a".into(),
            title: "A".into(),
            description: String::new(),
            thumbnail_url: None,
        }],
        selected_channels: HashSet::from(["channel-a".into()]),
        videos: vec![synthetic_video("removed")],
        event_rx: Some(rx),
        feed_owner: Some(owner),
        ..Default::default()
    };
    tx.send(Event::Subscriptions(Ok(vec![Subscription {
        channel_id: "channel-b".into(),
        title: "B".into(),
        description: String::new(),
        thumbnail_url: None,
    }])))
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(app.selected_channels.is_empty());
    assert!(app.videos.is_empty());
    assert!(app.feed_owner.is_none());
}

#[test]
fn replacing_feed_receiver_discards_late_results_after_logout_or_refresh() {
    let (late_tx, late_rx) = mpsc::channel();
    let (current_tx, current_rx) = mpsc::channel();
    let old_owner = FeedOwnerHandle::new();
    let old_cancellation = old_owner.cancellation();
    let current_owner = FeedOwnerHandle::new();
    let current_cancellation = current_owner.cancellation();
    let mut app = FeedlessApp {
        videos: vec![synthetic_video("current")],
        event_rx: Some(late_rx),
        feed_owner: Some(old_owner),
        ..Default::default()
    };
    app.cancel_feed();
    app.event_rx = Some(current_rx);
    app.feed_owner = Some(current_owner);
    assert!(late_tx
        .send(Event::Enriched {
            owner: old_cancellation,
            selected: vec![],
            videos: vec![]
        })
        .is_err());
    assert!(!current_cancellation.load(Ordering::Relaxed));
    drop(current_tx);
    app.poll_events(&egui::Context::default());
    assert_eq!(app.videos[0].title, "current");
}

#[test]
fn load_feed_busy_guard_preserves_existing_work() {
    let owner = FeedOwnerHandle::new();
    let cancellation = owner.cancellation();
    let mut app = FeedlessApp {
        feed_owner: Some(owner),
        session: Some(Session::new(String::new())),
        selected_channels: HashSet::from(["example-channel".into()]),
        active_job: Some(ActiveJob::Feed),
        notice: Some("existing work".into()),
        ..Default::default()
    };
    app.load_feed(&egui::Context::default());
    assert!(app.busy());
    assert_eq!(app.notice.as_deref(), Some("existing work"));
    assert!(app.error.is_none());
    assert!(app.event_rx.is_none());
    assert!(!cancellation.load(Ordering::Relaxed));
}
