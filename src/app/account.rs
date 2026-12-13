use super::feed::data_api_client;
use super::text;
use super::{spawn_worker, ActiveJob, Event, FeedlessApp, LogoutOutcome, Screen, Status};
use crate::{
    data::{
        model::{LocalState, Profile, Subscription},
        preferences::Preferences,
    },
    design::{
        images,
        theme::{apply_theme, Theme},
    },
    feed::{
        auth::{login_flow, revoke_token, session_access, Credentials, OAuthClient, Session},
        youtube::{fetch_profile, fetch_subscriptions},
        FeedError,
    },
    platform::{
        logging,
        storage::{
            clear_local_data, delete_credentials, load_preferences, preferences_path,
            save_credentials, save_json, StorageError,
        },
    },
};
use anyhow::Result;
use eframe::egui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Sender},
};

impl FeedlessApp {
    pub(super) fn handle_logged_in(
        &mut self,
        result: Result<(Session, String), String>,
        ctx: &egui::Context,
    ) {
        self.active_job = None;
        let refresh = std::mem::take(&mut self.pending_feed_refresh);
        match result {
            Ok((session, access_token)) => {
                self.reset_account();
                self.pending_feed_refresh = refresh;
                self.session = Some(session);
                self.screen = Screen::Feed;
                logging::info("Connected to YouTube. Loading subscriptions…");
                self.error = None;
                self.persist_cache();
                self.load_profile(ctx);
                self.load_subscriptions_with_access(access_token, ctx);
            }
            Err(message) => {
                self.set_status(Status::Error, message);
                if refresh {
                    self.load_feed(ctx);
                }
            }
        }
    }

    pub(super) fn handle_profile(&mut self, refresh_token: &str, result: Result<Profile, String>) {
        let Ok(profile) = result else {
            return;
        };
        if !self
            .session
            .as_ref()
            .is_some_and(|session| session.refresh_token == refresh_token)
        {
            return;
        }
        self.profile = profile;
        self.retain_images();
        self.persist_cache();
    }

    pub(super) fn handle_subscriptions(
        &mut self,
        result: Result<Vec<Subscription>, String>,
        ctx: &egui::Context,
    ) {
        self.active_job = None;
        let refresh = std::mem::take(&mut self.pending_feed_refresh) || result.is_ok();
        match result {
            Ok(items) => {
                self.subscriptions = items;
                self.subscriptions_imported = true;
                let previous = self.selected_channels.len();
                self.selected_channels
                    .retain(|id| self.subscriptions.iter().any(|item| &item.channel_id == id));
                if self.selected_channels.len() != previous {
                    self.cancel_feed();
                    self.videos.clear();
                }
                self.retain_images();
                self.notice = None;
                self.error = None;
                self.persist_cache();
            }
            Err(message) => self.set_status(Status::Error, message),
        }
        if refresh {
            self.load_feed(ctx);
        }
    }

    pub(super) fn handle_logged_out(&mut self, outcome: LogoutOutcome) {
        self.active_job = None;
        self.reset_account();
        self.close_player();
        self.screen = Screen::Login;
        self.settings_open = false;
        self.profile_open = false;
        self.cleanup_pending = outcome.cleanup_pending();
        self.notice = None;
        match outcome.message() {
            Some(message) => self.set_status(Status::Error, message),
            None => {
                self.error = None;
                logging::info("Signed out and cleared local app data.");
            }
        }
    }

    pub(super) fn restore_sign_in(
        &mut self,
        credentials: Result<Option<Credentials>, StorageError>,
        discover_client: impl FnOnce() -> Result<Option<OAuthClient>, StorageError>,
    ) {
        match credentials {
            Ok(Some(credentials)) => {
                self.client = Some(credentials.client);
                if !credentials.refresh_token.is_empty() {
                    self.session = Some(Session::new(credentials.refresh_token));
                    self.screen = Screen::Feed;
                }
            }
            Ok(None) => {}
            Err(error) => self.set_status(
                Status::Error,
                format!("Could not read saved sign-in: {}", text::storage(&error)),
            ),
        }
        if self.client.is_none() {
            match discover_client() {
                Ok(client) => self.client = client,
                Err(error) => {
                    let message = match self.error.take() {
                        Some(previous) => format!("{previous}\n{}", text::storage(&error)),
                        None => text::storage(&error),
                    };
                    self.set_status(Status::Error, message);
                }
            }
        }
    }

    pub(super) fn restore_state(&mut self, state: LocalState) {
        self.selected_channels = state.selected_channels.into_iter().collect();
        self.subscriptions_imported = state.subscriptions.is_some();
        self.subscriptions = state.subscriptions.unwrap_or_default();
        self.profile = state.profile.unwrap_or_default();
        self.videos = state.videos;
        self.watch_history = state.watch_history;
        self.watch_progress = state.watch_progress;
        self.watch_progress
            .retain(|video_id, _| self.watch_history.iter().any(|v| &v.video_id == video_id));
        if self.subscriptions_imported
            || !self.selected_channels.is_empty()
            || !self.videos.is_empty()
        {
            self.screen = Screen::Feed;
        }
    }

    pub(super) fn local_state(&self) -> LocalState {
        let mut selected_channels: Vec<_> = self.selected_channels.iter().cloned().collect();
        selected_channels.sort();
        LocalState {
            selected_channels,
            subscriptions: self
                .subscriptions_imported
                .then(|| self.subscriptions.clone()),
            profile: Some(self.profile.clone()),
            videos: self.videos.clone(),
            watch_history: self.watch_history.clone(),
            watch_progress: self.watch_progress.clone(),
        }
    }

    pub(super) fn persist_cache(&mut self) {
        let saved = self
            .state_path
            .as_ref()
            .map(|path| save_json(path, &self.local_state()));
        if let Some(Err(error)) = saved {
            self.set_status(
                Status::Error,
                format!("Could not save app data: {}", text::storage(&error)),
            );
        }
    }

    pub(super) fn restore_preferences(&mut self, ctx: &egui::Context) {
        match load_preferences(&self.state_path) {
            Ok(preferences) => {
                self.preferences = preferences;
                self.preference_error = None;
            }
            Err(error) => {
                self.preferences = Preferences::default();
                self.set_status(
                    Status::PreferenceError,
                    format!(
                        "Could not read theme preferences: {}",
                        text::storage(&error)
                    ),
                );
            }
        }
        apply_theme(ctx, self.preferences.theme);
    }

    pub(super) fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.preferences.theme = theme;
        apply_theme(ctx, theme);
        self.save_preferences();
        ctx.request_repaint();
    }

    pub(super) fn save_preferences(&mut self) {
        let saved = preferences_path(&self.state_path)
            .ok_or(StorageError::AppDataMissing)
            .and_then(|path| save_json(&path, &self.preferences));
        match saved {
            Ok(()) => self.preference_error = None,
            Err(error) => self.set_status(
                Status::PreferenceError,
                format!("Could not save preferences: {}", text::storage(&error)),
            ),
        }
    }

    pub(super) fn reset_account(&mut self) {
        self.session = None;
        self.profile_rx = None;
        self.profile = Profile::default();
        self.subscriptions.clear();
        self.subscriptions_imported = false;
        self.selected_channels.clear();
        self.videos.clear();
        self.watch_history.clear();
        self.watch_progress.clear();
        self.watch_history_open = false;
        self.images = images::ImageCache::default();
        self.pending_feed_refresh = false;
    }

    pub(super) fn login(&mut self) {
        let Some(client) = self.client.clone() else {
            self.set_status(Status::Error, "OAuth client configuration is unavailable.");
            return;
        };
        if self.busy() {
            return;
        }
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Login);
        self.error = None;
        self.pending_feed_refresh = false;
        self.set_status(Status::Notice, "Opening Google sign-in in your browser…");
        match &self.services.login_worker {
            Some(worker) => worker(client, tx),
            None => spawn_login(&self.ctx, client, tx),
        }
    }

    pub(super) fn load_profile(&mut self, ctx: &egui::Context) {
        let (Some(client), Some(session)) = (self.client.clone(), self.session.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.profile_rx = Some(rx);
        spawn_profile(client, session, tx, ctx.clone());
    }

    pub(super) fn load_subscriptions_with_access(
        &mut self,
        access_token: String,
        ctx: &egui::Context,
    ) {
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Subscriptions);
        spawn_subscriptions_with_access(access_token, tx, ctx.clone());
    }

    pub(super) fn load_subscriptions(&mut self, ctx: &egui::Context) {
        let Some(session) = self.session.clone() else {
            self.set_status(Status::Error, "Sign in to refresh your subscriptions.");
            return;
        };
        if self.busy() {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.set_status(
                Status::Error,
                "OAuth client is unavailable. Please sign in again.",
            );
            return;
        };
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Subscriptions);
        match &self.services.subscription_worker {
            Some(worker) => worker(client, session, tx, ctx.clone()),
            None => spawn_subscriptions(client, session, tx, ctx.clone()),
        }
    }

    pub(super) fn logout(&mut self) {
        if self.busy() {
            return;
        }
        let refresh = self
            .session
            .as_ref()
            .map(|session| session.refresh_token.clone());
        self.start_logout(refresh);
    }

    pub(super) fn start_logout(&mut self, refresh: Option<String>) {
        self.cancel_feed();
        self.close_player();
        self.profile_open = false;
        self.reset_account();
        self.reset_preferences();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Logout);
        self.error = None;
        self.set_status(Status::Notice, "Signing out and clearing local data…");
        spawn_logout(
            &self.ctx,
            refresh,
            self.state_path.clone().unwrap_or_default(),
            #[cfg(windows)]
            self.session_path.clone(),
            tx,
        );
    }

    pub(super) fn reset_preferences(&mut self) {
        self.preferences = Preferences::default();
        self.preference_error = None;
        apply_theme(&self.ctx, self.preferences.theme);
        self.clear_presence();
        #[cfg(windows)]
        {
            self.cookies = super::CookieState::default();
        }
    }
}

fn spawn_login(ctx: &egui::Context, client: OAuthClient, tx: Sender<Event>) {
    spawn_worker(ctx, move || {
        let result = login_flow(&client)
            .map_err(|error| text::feed(&error))
            .and_then(|(session, access_token)| {
                save_credentials(&Credentials {
                    client,
                    refresh_token: session.refresh_token.clone(),
                })
                .map_err(|error| text::storage(&error))?;
                Ok((session, access_token))
            });
        let _ = tx.send(Event::LoggedIn(result));
    });
}

fn spawn_profile(
    client_config: OAuthClient,
    session: Session,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    spawn_worker(&ctx, move || {
        let result = data_api_client()
            .and_then(|client| {
                let access = session_access(&client, &client_config, &session)?;
                fetch_profile(&client, &access)
            })
            .map_err(|error| text::feed(&error));
        let _ = tx.send(Event::Profile {
            refresh_token: session.refresh_token,
            result,
        });
    });
}

fn spawn_subscriptions_with_access(access_token: String, tx: Sender<Event>, ctx: egui::Context) {
    spawn_worker(&ctx, move || {
        let result = data_api_client()
            .and_then(|client| fetch_subscriptions(&client, &access_token))
            .map_err(|error| text::feed(&error));
        let _ = tx.send(Event::Subscriptions(result));
    });
}

fn spawn_subscriptions(
    client_config: OAuthClient,
    session: Session,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    spawn_worker(&ctx, move || {
        let result = data_api_client()
            .and_then(|client| {
                let access = session_access(&client, &client_config, &session)?;
                fetch_subscriptions(&client, &access)
            })
            .map_err(|error| text::feed(&error));
        let _ = tx.send(Event::Subscriptions(result));
    });
}

pub(super) fn run_logout(
    refresh_token: Option<&str>,
    revoke: impl FnOnce(&str) -> Result<(), FeedError>,
    clear_local: impl FnOnce() -> std::io::Result<()>,
    clear_credentials: impl FnOnce() -> Result<(), StorageError>,
) -> LogoutOutcome {
    let remote_error = refresh_token.and_then(|token| {
        revoke(token)
            .err()
            .map(|error| format!("Google revocation failed: {}", text::feed(&error)))
    });
    let cache_error = clear_local()
        .err()
        .map(|error| format!("Could not clear local app data: {error}"));
    let credential_error = clear_credentials()
        .err()
        .map(|error| format!("Could not clear saved sign-in: {}", text::storage(&error)));
    LogoutOutcome {
        remote_error,
        cache_error,
        credential_error,
    }
}

fn spawn_logout(
    ctx: &egui::Context,
    refresh_token: Option<String>,
    state_path: PathBuf,
    #[cfg(windows)] session_path: Option<PathBuf>,
    tx: Sender<Event>,
) {
    spawn_worker(ctx, move || {
        let outcome = run_logout(
            refresh_token.as_deref(),
            revoke_token,
            || {
                clear_local_data(&state_path)?;
                #[cfg(windows)]
                if let Some(path) = session_path.as_deref() {
                    crate::cookies::cache::forget(path)?;
                }
                Ok(())
            },
            delete_credentials,
        );
        let _ = tx.send(Event::LoggedOut(outcome));
    });
}
