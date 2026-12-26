use super::support::{settings_app, synthetic_path, synthetic_video};
use crate::app::account::run_logout;
use crate::app::text;
use crate::app::{
    ActiveJob, CancelToken, Event, FeedlessApp, LogoutOutcome, Page, Work, Workspace,
};
use crate::data::model::{LocalState, Profile};
use crate::data::preferences::Preferences;
use crate::design::theme::Theme;
use crate::feed::auth::{Credentials, OAuthClient, Session};
use crate::feed::youtube::fetch_subscriptions_with;
use crate::feed::FeedError;
use crate::platform::storage::{
    clear_local_data, load_preferences, load_state, preferences_path, StorageError,
};
use eframe::egui::{self, Color32};
use std::{fs, sync::mpsc, sync::Arc};

#[test]
fn logout_outcomes_preserve_all_errors_and_retry_only_local_failures() {
    use std::cell::Cell;
    for remote_failure in [false, true] {
        for cache_failure in [false, true] {
            for credential_failure in [false, true] {
                let calls = Cell::new(0);
                let outcome = run_logout(
                    Some("synthetic-token"),
                    |token| {
                        assert_eq!(token, "synthetic-token");
                        calls.set(calls.get() | 1);
                        if remote_failure {
                            Err(FeedError::Io)
                        } else {
                            Ok(())
                        }
                    },
                    || {
                        calls.set(calls.get() | 2);
                        if cache_failure {
                            Err(std::io::Error::other("cache error"))
                        } else {
                            Ok(())
                        }
                    },
                    || {
                        calls.set(calls.get() | 4);
                        if credential_failure {
                            Err(StorageError::Technical(anyhow::anyhow!("credential error")))
                        } else {
                            Ok(())
                        }
                    },
                );
                assert_eq!(calls.get(), 7);
                let message = outcome.message().unwrap_or_default();
                for (failed, text) in [
                    (remote_failure, "Google revocation failed"),
                    (cache_failure, "Could not clear local app data"),
                    (credential_failure, "Could not clear saved sign-in"),
                ] {
                    assert_eq!(message.contains(text), failed);
                }
                let (tx, rx) = mpsc::channel();
                let mut app = FeedlessApp {
                    work: Work {
                        active: Some(ActiveJob::Logout),
                        events: Some(rx),
                        sender: Some(tx.clone()),
                        ..Default::default()
                    },
                    notice: Some("Signing out…".into()),
                    ..Default::default()
                };
                tx.send(Event::LoggedOut(outcome)).unwrap();
                app.poll_events(&egui::Context::default());
                assert!(!app.busy());
                assert_eq!(app.cleanup_pending, cache_failure || credential_failure);
                assert_eq!(
                    app.error.is_some(),
                    remote_failure || cache_failure || credential_failure
                );
                if remote_failure {
                    assert!(!app
                        .error
                        .as_deref()
                        .unwrap()
                        .contains("Local data was cleared"));
                    assert!(app.notice.is_none());
                }
                let retry = run_logout(
                    None,
                    |_| panic!("local retry must not revoke"),
                    || Ok(()),
                    || Ok(()),
                );
                app.work.active = Some(ActiveJob::Logout);
                tx.send(Event::LoggedOut(retry)).unwrap();
                app.poll_events(&egui::Context::default());
                assert!(!app.cleanup_pending);
                assert!(app.error.is_none());
                assert!(app.notice.is_none());
            }
        }
    }
}

#[test]
fn account_reset_clears_account_fields_and_preserves_configuration() {
    let ctx = egui::Context::default();
    let logo = ctx.load_texture(
        "logo",
        egui::ColorImage::new([1, 1], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let logo_id = logo.id();
    let image = ctx.load_texture(
        "account",
        egui::ColorImage::new([1, 1], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let image_id = image.id();
    let (tx, rx) = mpsc::channel();
    let mut app = settings_app(3);
    app.workspace.session = Some(Session::new("old session".into()));
    app.workspace.profile = Profile {
        name: "old account".into(),
        photo_url: Some("old photo".into()),
    };
    app.workspace.subscriptions_imported = true;
    app.workspace.videos.push(synthetic_video("old video"));
    app.images.insert_texture("account", image);
    app.work.feed_refresh = true;
    app.preferences.theme = Theme::LightRose;
    app.preference_error = Some("preference error".into());
    app.workspace.client = Some(OAuthClient {
        client_id: "retained client".into(),
        client_secret: "retained secret".into(),
    });
    let path = synthetic_path("reset");
    app.state_path = Some(path.clone());
    app.header_logo = Some(logo);
    app.work.events = Some(rx);
    app.work.sender = Some(tx.clone());
    app.work.active = Some(ActiveJob::Login);
    app.notice = Some("transition notice".into());
    let gate = app.metadata_gate.clone();
    let screen = app.page;
    app.reset_account();
    assert!(app.workspace.session.is_none());
    tx.send(Event::Profile {
        refresh_token: "old session".into(),
        result: Ok(Profile::default()),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.workspace.profile.name, "YouTube");
    assert!(app.workspace.profile.photo_url.is_none());
    assert!(app.workspace.subscriptions.is_empty());
    assert!(!app.workspace.subscriptions_imported);
    assert!(app.workspace.selected_channels.is_empty());
    assert!(app.workspace.videos.is_empty());
    assert!(!app.work.feed_refresh);
    assert!(ctx.tex_manager().read().meta(image_id).is_none());
    assert_eq!(app.header_logo.as_ref().unwrap().id(), logo_id);
    assert_eq!(app.preferences.theme, Theme::LightRose);
    assert_eq!(app.preference_error.as_deref(), Some("preference error"));
    assert_eq!(
        app.workspace.client.as_ref().unwrap().client_id,
        "retained client"
    );
    assert_eq!(
        app.workspace.client.as_ref().unwrap().client_secret,
        "retained secret"
    );
    assert_eq!(app.state_path.as_ref(), Some(&path));
    assert!(Arc::ptr_eq(&app.metadata_gate, &gate));
    assert_eq!(app.work.active, Some(ActiveJob::Login));
    assert_eq!(app.page, screen);
    assert_eq!(app.notice.as_deref(), Some("transition notice"));
    tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
}

#[test]
fn invalid_later_subscription_id_preserves_account_cache_and_selection() {
    let mut calls = 0;
    let result = fetch_subscriptions_with(|_| {
        calls += 1;
        match calls {
            1 => Ok(
                serde_json::json!({"items": [{"contentDetails": {"channelId": "valid"}}], "nextPageToken": "second"}),
            ),
            2 => Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "bad/id"}}]})),
            _ => panic!("unexpected page"),
        }
    });
    assert_eq!(calls, 2);
    let error = text::feed(&result.unwrap_err());
    assert!(error.contains("invalid channel ID"));

    let path = synthetic_path("invalid-subscription-id");
    let (tx, rx) = mpsc::channel();
    let mut app = settings_app(3);
    app.workspace.subscriptions_imported = true;
    app.workspace.videos.push(synthetic_video("cached"));
    app.state_path = Some(path.clone());
    app.persist_cache();
    assert!(app.error.is_none());
    let state = serde_json::to_value(app.local_state()).unwrap();
    let saved = fs::read(&path).unwrap();
    app.work.active = Some(ActiveJob::Subscriptions);
    app.work.events = Some(rx);
    assert!(!app.work.feed_refresh);
    tx.send(Event::Subscriptions(Err(error.clone()))).unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(serde_json::to_value(app.local_state()).unwrap(), state);
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(app.error.as_deref(), Some(error.as_str()));
    assert!(!app.busy());
    assert!(!app.work.feed_refresh);
    assert!(app.work.feed.is_none());
    fs::remove_file(path).unwrap();
}

#[test]
fn profile_result_survives_feed_work_without_clearing_busy() {
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        workspace: Workspace {
            session: Some(Session::new("synthetic-session".into())),
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.send(Event::Profile {
        refresh_token: "synthetic-session".into(),
        result: Ok(Profile {
            name: "Viewer".into(),
            photo_url: Some("https://example.com/photo.png".into()),
        }),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.workspace.profile.name, "Viewer");
    assert_eq!(
        app.workspace.profile.photo_url.as_deref(),
        Some("https://example.com/photo.png")
    );
    assert!(app.busy());
    tx.send(Event::Profile {
        refresh_token: "old-session".into(),
        result: Ok(Profile::default()),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.workspace.profile.name, "Viewer");
}

#[test]
fn profile_refresh_failure_preserves_cached_account_and_feed_work() {
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        workspace: Workspace {
            session: Some(Session::new("session".into())),
            profile: Profile {
                name: "Cached account".into(),
                photo_url: Some("https://example.com/cached.png".into()),
            },
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.send(Event::Profile {
        refresh_token: "session".into(),
        result: Err("offline".into()),
    })
    .unwrap();
    app.poll_events(&egui::Context::default());
    assert_eq!(app.workspace.profile.name, "Cached account");
    assert_eq!(
        app.workspace.profile.photo_url.as_deref(),
        Some("https://example.com/cached.png")
    );
    assert!(app.busy());
    assert!(app.error.is_none());

    let mut unauthenticated = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Feed),
            ..Default::default()
        },
        ..Default::default()
    };
    unauthenticated.load_profile(&egui::Context::default());
    assert!(unauthenticated.work.events.is_none());
    assert!(unauthenticated.busy());
}

#[test]
fn preferences_default_missing_unknown_and_round_trip_in_an_isolated_directory() {
    let directory = synthetic_path("preferences").with_extension("");
    let state = Some(directory.join("state.json"));
    let path = preferences_path(&state).unwrap();
    assert_eq!(path, directory.join("preferences.json"));
    assert_eq!(load_preferences(&None).unwrap(), Preferences::default());
    assert_eq!(load_preferences(&state).unwrap(), Preferences::default());
    for input in ["{}", r#"{"theme":"future-theme"}"#] {
        fs::create_dir_all(&directory).unwrap();
        fs::write(&path, input).unwrap();
        assert_eq!(load_preferences(&state).unwrap(), Preferences::default());
    }
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        state_path: state.clone(),
        ..Default::default()
    };
    for theme in Theme::ALL {
        app.set_theme(&ctx, theme);
        assert!(app.preference_error.is_none());
        assert!(app.error.is_none());
        assert_eq!(load_preferences(&state).unwrap().theme, theme);
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 5);
        assert_eq!(value["cookies"], "DefaultBrowser");
        assert_eq!(value["volume"], serde_json::Value::Null);
        assert_eq!(value["discord_presence"], false);
        assert_eq!(value["time_limit_minutes"], serde_json::Value::Null);
        assert_eq!(value["theme"], serde_json::to_value(theme).unwrap());
        assert!(!path.with_extension("tmp").exists());
        let mut restored = FeedlessApp {
            state_path: state.clone(),
            ..Default::default()
        };
        restored.restore_preferences(&ctx);
        assert_eq!(restored.preferences.theme, theme);
        assert!(restored.preference_error.is_none());
        assert!(restored.error.is_none());
        assert_eq!(ctx.style().visuals.panel_fill, theme.palette().background);
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn preference_read_and_write_errors_are_nonfatal_and_keep_the_selected_theme() {
    let directory = synthetic_path("preference-errors").with_extension("");
    fs::create_dir_all(&directory).unwrap();
    let state = Some(directory.join("state.json"));
    let path = preferences_path(&state).unwrap();
    let ctx = egui::Context::default();
    let mut app = FeedlessApp {
        state_path: state.clone(),
        ..Default::default()
    };
    for input in ["{", r#"{"theme":null}"#, r#"{"theme":42}"#] {
        fs::write(&path, input).unwrap();
        app.restore_preferences(&ctx);
        assert_eq!(app.preferences, Preferences::default());
        assert!(app
            .preference_error
            .as_deref()
            .unwrap()
            .contains("Could not read theme preferences"));
        assert!(ctx.style().visuals.dark_mode);
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(load_preferences(&state).is_err());
    app.restore_preferences(&ctx);
    assert!(app
        .preference_error
        .as_deref()
        .unwrap()
        .contains("Could not read theme preferences"));
    app.set_theme(&ctx, Theme::LightAmber);
    assert_eq!(app.preferences.theme, Theme::LightAmber);
    assert_eq!(
        ctx.style().visuals.panel_fill,
        Theme::LightAmber.palette().background
    );
    assert!(app
        .preference_error
        .as_deref()
        .unwrap()
        .contains("Could not save preferences"));
    app.state_path = None;
    app.set_theme(&ctx, Theme::LightBlue);
    assert_eq!(app.preferences.theme, Theme::LightBlue);
    assert!(app
        .preference_error
        .as_deref()
        .unwrap()
        .contains("app data directory is unavailable"));
    assert!(app.error.is_none());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn theme_preferences_do_not_change_cache_and_logout_clears_them() {
    let directory = synthetic_path("theme-logout").with_extension("");
    let state = directory.join("state.json");
    let ctx = egui::Context::default();
    let mut app = settings_app(3);
    app.state_path = Some(state.clone());
    app.workspace.videos.push(synthetic_video("cached video"));
    app.persist_cache();
    let original = fs::read(&state).unwrap();
    app.set_theme(&ctx, Theme::LightRose);
    assert_eq!(fs::read(&state).unwrap(), original);
    assert_eq!(load_state(&app.state_path).unwrap().videos.len(), 1);
    app.persist_cache();
    let preferences = preferences_path(&app.state_path).unwrap();
    assert_eq!(
        load_preferences(&app.state_path).unwrap().theme,
        Theme::LightRose
    );
    fs::write(state.with_extension("tmp"), b"unfinished cache").unwrap();
    fs::write(preferences.with_extension("tmp"), b"unfinished preferences").unwrap();
    clear_local_data(&state).unwrap();
    assert!(!state.exists());
    assert!(!state.with_extension("tmp").exists());
    assert!(!preferences.exists());
    assert!(!preferences.with_extension("tmp").exists());
    app.reset_preferences(&egui::Context::default());
    assert_eq!(app.preferences, Preferences::default());
    assert_eq!(app.preferences.volume_percent(), 100);
    assert_eq!(
        load_preferences(&app.state_path).unwrap(),
        Preferences::default()
    );
    let (tx, rx) = mpsc::channel();
    app.work.events = Some(rx);
    app.work.sender = Some(tx.clone());
    app.work.active = Some(ActiveJob::Logout);
    tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
    app.poll_events(&ctx);
    assert_eq!(app.page, Page::Login);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sign_in_restore_falls_back_on_credential_error_but_prefers_saved_client() {
    let path = synthetic_path("client-fallback");
    fs::write(
        &path,
        r#"{"installed":{"client_id":"local-client","client_secret":"local-secret"}}"#,
    )
    .unwrap();
    let mut app = FeedlessApp::default();
    app.restore_sign_in(
        Err(StorageError::Technical(anyhow::anyhow!(
            "synthetic credential error"
        ))),
        || crate::platform::storage::load_client(&path),
    );
    assert_eq!(
        app.workspace.client.as_ref().unwrap().client_id,
        "local-client"
    );
    assert!(app.workspace.session.is_none());
    assert_eq!(
        app.error.as_deref(),
        Some("Could not read saved sign-in: synthetic credential error")
    );

    let mut app = FeedlessApp::default();
    app.restore_sign_in(
        Ok(Some(Credentials {
            client: OAuthClient {
                client_id: "saved-client".into(),
                client_secret: "saved-secret".into(),
            },
            refresh_token: "saved-refresh".into(),
        })),
        || panic!("saved client must skip executable resolution and configuration reads"),
    );
    assert_eq!(
        app.workspace.client.as_ref().unwrap().client_id,
        "saved-client"
    );
    assert_eq!(
        app.workspace.session.as_ref().unwrap().refresh_token,
        "saved-refresh"
    );
    assert_eq!(app.page, Page::Feed);
    assert!(app.error.is_none());
    fs::remove_file(path).unwrap();
}

#[test]
fn saved_credentials_bypass_client_discovery_even_without_a_refresh_token() {
    for refresh in ["", "saved-refresh"] {
        let mut app = FeedlessApp::default();
        app.restore_sign_in(
            Ok(Some(Credentials {
                client: OAuthClient {
                    client_id: "saved-client".into(),
                    client_secret: "saved-secret".into(),
                },
                refresh_token: refresh.into(),
            })),
            || panic!("must not resolve current_exe or read either config path"),
        );
        assert_eq!(app.workspace.client.unwrap().client_id, "saved-client");
        assert_eq!(app.workspace.session.is_some(), !refresh.is_empty());
        assert_eq!(app.page == Page::Feed, !refresh.is_empty());
        assert!(app.error.is_none());
    }
}

#[test]
fn client_discovery_failures_remain_visible_with_prior_startup_errors() {
    for credential_failure in [false, true] {
        let mut app = FeedlessApp {
            error: Some("Could not read saved feed: synthetic cache error".into()),
            ..Default::default()
        };
        let credentials = if credential_failure {
            Err(StorageError::Technical(anyhow::anyhow!(
                "synthetic credential error"
            )))
        } else {
            Ok(None)
        };
        app.restore_sign_in(credentials, || {
            Err(StorageError::ExecutablePath {
                kind: crate::platform::storage::ConfigKind::OAuthClient,
                source: std::io::Error::other("synthetic failure"),
            })
        });
        let message = app.error.unwrap();
        assert!(message.contains("Could not resolve executable path"));
        assert!(message.contains(if credential_failure {
            "Could not read saved sign-in: synthetic credential error"
        } else {
            "Could not read saved feed: synthetic cache error"
        }));
        assert!(app.workspace.client.is_none());
        assert!(app.workspace.session.is_none());
    }
}

#[test]
fn absent_client_config_keeps_cached_feed_available() {
    let mut app = FeedlessApp::default();
    app.restore_state(LocalState {
        selected_channels: vec!["channel-a".into()],
        videos: vec![synthetic_video("cached without OAuth")],
        ..Default::default()
    });
    app.restore_sign_in(Ok(None), || Ok(None));
    assert!(app.workspace.client.is_none());
    assert!(app.workspace.session.is_none());
    assert!(app.error.is_none());
    assert_eq!(app.page, Page::Feed);
    assert!(app.workspace.selected_channels.contains("channel-a"));
    assert_eq!(app.workspace.videos[0].title, "cached without OAuth");
    let ctx = egui::Context::default();
    app.open_settings(&ctx);
    assert!(app.settings_open);
    assert!(!app.busy());
    assert!(app.work.events.is_none());
    assert!(app.error.is_none());
    assert_eq!(app.workspace.videos[0].title, "cached without OAuth");
    app.settings_open = false;
    let owner = CancelToken::new();
    let cancellation = owner.shared();
    app.work.feed = Some(owner);
    app.work.active = Some(ActiveJob::Feed);
    app.open_settings(&ctx);
    assert!(app.owns_feed(&cancellation));
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    assert!(app.error.is_none());
    assert!(app.modal_visible());
}

#[test]
fn pending_login_url_clears_when_login_ends_or_another_job_begins() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::channel();
    let mut app = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Login),
            login_url: Some("https://accounts.google.com/o/oauth2/v2/auth?state=synthetic".into()),
            events: Some(rx),
            sender: Some(tx.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    tx.send(Event::LoggedIn(Err("synthetic login failure".into())))
        .unwrap();
    app.poll_events(&ctx);
    assert!(app.work.login_url.is_none());
    app.work.begin(ActiveJob::Login);
    app.work.login_url = Some("https://accounts.google.com/".into());
    app.work.begin(ActiveJob::Logout);
    assert!(app.work.login_url.is_none());
    app.work.begin(ActiveJob::Login);
    app.work.login_url = Some("https://accounts.google.com/".into());
    app.work.begin_feed(CancelToken::new());
    assert!(app.work.login_url.is_none());
}

#[test]
fn logout_returns_to_login_and_retains_client() {
    let (tx, rx) = mpsc::channel();
    let client = OAuthClient {
        client_id: "test.apps.googleusercontent.com".into(),
        client_secret: "test-secret".into(),
    };
    let mut app = FeedlessApp {
        workspace: Workspace {
            client: Some(client.clone()),
            ..Default::default()
        },
        work: Work {
            events: Some(rx),
            sender: Some(tx.clone()),
            active: Some(ActiveJob::Logout),
            ..Default::default()
        },
        page: Page::Feed,
        ..Default::default()
    };
    tx.send(Event::LoggedOut(LogoutOutcome::default()))
        .expect("send logout event");

    app.poll_events(&egui::Context::default());

    assert_eq!(app.page, Page::Login);
    assert_eq!(
        app.workspace.client.map(|value| value.client_id),
        Some(client.client_id)
    );
    assert!(!app.cleanup_pending);
}
