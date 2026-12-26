use super::support::{synthetic_path, synthetic_video};
use crate::app::feed::{run_metadata_operation, spawn_feed};
use crate::app::{
    ActiveJob, CancelToken, Event, FeedlessApp, LogoutOutcome, Page, Work, Workspace,
};
use crate::data::model::{
    merge_video_metadata, same_selection, LocalState, Subscription, VideoMetadata, WatchProgress,
};
use crate::feed::auth::{OAuthClient, Session};
use crate::feed::rss;
use crate::platform::storage::load_state;
use eframe::egui;
use std::{
    collections::{BTreeMap, HashSet},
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
                work: Work {
                    active: job,
                    feed: has_owner.then(CancelToken::new),
                    ..Default::default()
                },
                ..Default::default()
            };
            let cancelled = app.work.feed.as_ref().map(CancelToken::shared);
            app.cancel_feed();
            assert!(app.work.feed.is_none());
            assert_eq!(app.work.active, job.filter(|job| *job != ActiveJob::Feed));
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
        workspace: Workspace {
            selected_channels: HashSet::from(["invalid/channel".into()]),
            videos: vec![synthetic_video("cached")],
            ..Default::default()
        },
        work: Work {
            active: Some(ActiveJob::Subscriptions),
            events: Some(rx),
            sender: Some(tx.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.send(Event::Subscriptions(Err("import failed".into())))
        .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(!app.busy());
    assert!(!app.work.feed_refresh);
    assert!(app.work.feed.is_none());
    assert_eq!(app.workspace.videos[0].title, "cached");
    assert_eq!(app.error.as_deref(), Some("import failed"));
    assert!(app.work.events.as_ref().unwrap().try_recv().is_err());
}

#[test]
fn successful_import_refreshes_once_without_pending_demand() {
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["invalid/channel".into()]),
            ..Default::default()
        },
        work: Work {
            active: Some(ActiveJob::Subscriptions),
            events: Some(rx),
            sender: Some(tx.clone()),
            ..Default::default()
        },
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
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    assert!(!app.work.feed_refresh);
    {
        let rx = app.work.events.as_ref().unwrap();
        let Event::Feed { owner, result } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected feed")
        };
        assert!(app.owns_feed(&owner));
        assert_eq!(result.unwrap().1, ["invalid/channel"]);
        assert!(rx.try_recv().is_err());
    }
    tx.send(Event::Subscriptions(Err("late".into()))).unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
}

#[test]
fn cached_feed_restores_legacy_selections_without_auth_or_catalog() {
    let state: LocalState =
        serde_json::from_str(r#"{"selected_channels":["legacy-channel"]}"#).unwrap();
    let mut app = FeedlessApp::default();
    app.restore_state(state);
    assert!(app.workspace.selected_channels.contains("legacy-channel"));
    assert!(!app.workspace.subscriptions_imported);
    assert!(app.workspace.subscriptions.is_empty());
    assert!(app.workspace.session.is_none());
    assert_eq!(app.page, Page::Feed);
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
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![cached],
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            feed: Some(owner),
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        state_path: Some(path.clone()),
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
    for videos in [&app.workspace.videos, &saved.videos] {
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
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![video],
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            active: Some(ActiveJob::Feed),
            feed: Some(owner),
            ..Default::default()
        },
        notice: Some("previous notice".into()),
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
    assert_eq!(app.workspace.videos[0].title, "previous");
    assert!(app.notice.is_none());

    merge_video_metadata(
        &mut app.workspace.videos,
        vec![VideoMetadata {
            video_id: "stale-video".into(),
            duration: Some(30),
            view_count: Some(100),
        }],
    );
    assert_eq!(app.workspace.videos[0].duration, None);
    assert!(!same_selection(
        &app.workspace.selected_channels,
        &["another-channel".into()]
    ));
}

#[test]
fn partial_feed_failure_reports_channels_and_later_success_clears_notice() {
    let (tx, rx) = mpsc::channel();
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["channel-a".into(), "channel-b".into()]),
            videos: vec![synthetic_video("previous")],
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            active: Some(ActiveJob::Feed),
            feed: Some(owner),
            ..Default::default()
        },
        ..Default::default()
    };
    let selected = vec!["channel-a".into(), "channel-b".into()];
    tx.send(Event::Feed {
        owner: cancellation,
        result: Ok((
            rss::FeedResult {
                videos: vec![synthetic_video("refreshed")],
                successful_channels: 1,
                failed_channels: 1,
            },
            selected.clone(),
        )),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.workspace.videos[0].title, "refreshed");
    assert_eq!(
        app.notice.as_deref(),
        Some("1 channel couldn't be refreshed.")
    );

    let owner = CancelToken::new();
    let cancellation = owner.shared();
    app.work.feed = Some(owner);
    app.work.active = Some(ActiveJob::Feed);
    tx.send(Event::Feed {
        owner: cancellation,
        result: Ok((
            rss::FeedResult {
                videos: vec![synthetic_video("refreshed")],
                successful_channels: 2,
                failed_channels: 0,
            },
            selected,
        )),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(app.notice.is_none());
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
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let app = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Subscriptions),
            events: Some(rx),
            sender: Some(tx.clone()),
            feed: Some(owner),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!cancellation.load(Ordering::Relaxed));
    drop(app);
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(tx.send(Event::LoggedOut(LogoutOutcome::default())).is_err());
}

#[test]
fn empty_selection_cancels_metadata_and_clears_cached_feed() {
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            videos: vec![synthetic_video("previous")],
            ..Default::default()
        },
        work: Work {
            feed: Some(owner),
            ..Default::default()
        },
        ..Default::default()
    };
    app.load_feed(&egui::Context::default());
    assert!(cancellation.load(Ordering::Relaxed));
    assert!(app.work.feed.is_none());
    assert!(app.workspace.videos.is_empty());
    assert!(!app.busy());
}

#[test]
fn stale_same_selection_feed_and_enrichment_events_are_ignored_after_a_to_b_to_a() {
    let (tx, rx) = mpsc::channel();
    let old_owner = CancelToken::new();
    let old_cancellation = old_owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![synthetic_video("preserved")],
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            feed: Some(old_owner),
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        ..Default::default()
    };
    app.workspace.selected_channels = HashSet::from(["channel-b".into()]);
    app.cancel_feed();
    app.workspace.selected_channels = HashSet::from(["channel-a".into()]);
    let current_owner = CancelToken::new();
    let current_cancellation = current_owner.shared();
    app.work.feed = Some(current_owner);
    app.work.active = Some(ActiveJob::Feed);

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
    assert_eq!(app.workspace.videos[0].title, "current feed");
    assert_eq!(app.workspace.videos[0].duration, Some(30));
    assert_eq!(app.workspace.videos[0].view_count, Some(40));
    assert_eq!(app.error, None);
    assert!(!app.busy());
}

#[test]
fn channel_removal_prunes_only_its_watch_history_and_progress_and_persists() {
    let path = synthetic_path("prune-channel-history");
    let mut removed = synthetic_video("removed channel video");
    removed.video_id = "removed-001".into();
    removed.channel_id = "channel-a".into();
    let mut kept = synthetic_video("kept channel video");
    kept.video_id = "kept-001".into();
    kept.channel_id = "channel-b".into();
    let mut legacy = synthetic_video("legacy channel video");
    legacy.video_id = "legacy-001".into();
    legacy.channel_id.clear();
    let mut app = FeedlessApp {
        workspace: Workspace {
            selected_channels: HashSet::from(["channel-a".into(), "channel-b".into()]),
            watch_history: vec![removed.clone(), kept.clone(), legacy.clone()],
            watch_progress: BTreeMap::from([
                (
                    removed.video_id.clone(),
                    WatchProgress {
                        video_id: removed.video_id.clone(),
                        position_seconds: 10,
                        duration_seconds: Some(100),
                    },
                ),
                (
                    kept.video_id.clone(),
                    WatchProgress {
                        video_id: kept.video_id.clone(),
                        position_seconds: 20,
                        duration_seconds: Some(100),
                    },
                ),
                (
                    legacy.video_id.clone(),
                    WatchProgress {
                        video_id: legacy.video_id.clone(),
                        position_seconds: 30,
                        duration_seconds: Some(100),
                    },
                ),
            ]),
            ..Default::default()
        },
        state_path: Some(path.clone()),
        ..Default::default()
    };
    app.move_settings_channel("channel-a".into(), true);
    let ids: Vec<_> = app
        .workspace
        .watch_history
        .iter()
        .map(|video| video.video_id.as_str())
        .collect();
    assert_eq!(ids, ["kept-001", "legacy-001"]);
    assert_eq!(app.workspace.watch_progress.len(), 2);
    assert!(app.workspace.watch_progress.contains_key("kept-001"));
    assert!(app.workspace.watch_progress.contains_key("legacy-001"));
    assert!(!app.workspace.watch_progress.contains_key("removed-001"));
    let saved = load_state(&Some(path.clone())).unwrap();
    let saved_ids: Vec<_> = saved
        .watch_history
        .iter()
        .map(|video| video.video_id.as_str())
        .collect();
    assert_eq!(saved_ids, ["kept-001", "legacy-001"]);
    assert_eq!(
        saved
            .watch_progress
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["kept-001", "legacy-001"]
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn clearing_watch_history_empties_history_and_progress_and_persists() {
    let path = synthetic_path("clear-watch-history");
    let mut video = synthetic_video("watched video");
    video.video_id = "watched-001".into();
    let mut app = FeedlessApp {
        workspace: Workspace {
            watch_history: vec![video.clone()],
            watch_progress: BTreeMap::from([(
                video.video_id.clone(),
                WatchProgress {
                    video_id: video.video_id.clone(),
                    position_seconds: 45,
                    duration_seconds: Some(100),
                },
            )]),
            ..Default::default()
        },
        state_path: Some(path.clone()),
        ..Default::default()
    };
    app.workspace.clear_watch_history();
    assert!(app.workspace.watch_history.is_empty());
    assert!(app.workspace.watch_progress.is_empty());
    app.persist_cache();
    let saved = load_state(&Some(path.clone())).unwrap();
    assert!(saved.watch_history.is_empty());
    assert!(saved.watch_progress.is_empty());
    fs::remove_file(path).unwrap();
}

#[test]
fn subscription_pruning_cancels_feed_and_clears_removed_channel_videos() {
    let (tx, rx) = mpsc::channel();
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            subscriptions: vec![Subscription {
                channel_id: "channel-a".into(),
                title: "A".into(),
                description: String::new(),
                thumbnail_url: None,
            }],
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![synthetic_video("removed")],
            ..Default::default()
        },
        work: Work {
            active: Some(ActiveJob::Subscriptions),
            events: Some(rx),
            sender: Some(tx.clone()),
            feed: Some(owner),
            ..Default::default()
        },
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
    assert!(app.workspace.selected_channels.is_empty());
    assert!(app.workspace.videos.is_empty());
    assert!(app.work.feed.is_none());
}

#[test]
fn late_feed_results_cannot_override_the_current_owner() {
    let (tx, rx) = mpsc::channel();
    let old_owner = CancelToken::new();
    let current_owner = CancelToken::new();
    let current_cancellation = current_owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            videos: vec![synthetic_video("current")],
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            feed: Some(current_owner),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.send(Event::Feed {
        owner: old_owner.shared(),
        result: Ok((
            rss::FeedResult {
                videos: vec![synthetic_video("stale")],
                successful_channels: 1,
                failed_channels: 0,
            },
            vec![],
        )),
    })
    .unwrap();
    tx.send(Event::Enriched {
        owner: old_owner.shared(),
        selected: vec![],
        videos: vec![],
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert!(!current_cancellation.load(Ordering::Relaxed));
    assert_eq!(app.workspace.videos[0].title, "current");
}

#[test]
fn load_feed_busy_guard_preserves_existing_work() {
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    let mut app = FeedlessApp {
        workspace: Workspace {
            session: Some(Session::new(String::new())),
            selected_channels: HashSet::from(["example-channel".into()]),
            ..Default::default()
        },
        work: Work {
            feed: Some(owner),
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        notice: Some("existing work".into()),
        ..Default::default()
    };
    app.load_feed(&egui::Context::default());
    assert!(app.busy());
    assert_eq!(app.notice.as_deref(), Some("existing work"));
    assert!(app.error.is_none());
    assert!(app.work.events.is_none());
    assert!(!cancellation.load(Ordering::Relaxed));
}
