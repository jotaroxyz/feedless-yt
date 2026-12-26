use super::feed::data_api_client;
use super::text;
use super::{spawn_worker, ActiveJob, Event, FeedlessApp, LogoutOutcome, Page, Status};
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
        auth::{revoke_token, session_access, Credentials, OAuthClient, Session},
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
use std::{path::PathBuf, sync::mpsc::Sender};

impl FeedlessApp {
    pub(super) fn handle_logged_in(
        &mut self,
        result: Result<(Session, String), String>,
        ctx: &egui::Context,
    ) {
        self.work.end();
        let refresh = self.work.take_feed_refresh();
        #[cfg(windows)]
        let sign_in = self
            .cookies
            .session
            .as_ref()
            .is_some_and(|session| session.kind == super::SessionKind::Login);
        match result {
            Ok((session, access_token)) => {
                self.reset_account();
                if refresh {
                    self.work.demand_feed_refresh();
                }
                self.workspace.session = Some(session);
                self.page = Page::Feed;
                logging::info("account connected stage=loading_subscriptions");
                self.error = None;
                self.persist_cache();
                #[cfg(windows)]
                if sign_in {
                    self.cookies.login = None;
                    self.session_navigate(crate::cookies::session::HOME);
                }
                self.load_profile(ctx);
                self.load_subscriptions_with_access(access_token, ctx);
            }
            Err(message) => {
                #[cfg(windows)]
                if sign_in {
                    self.cookies.session = None;
                    self.cookies.login = None;
                }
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
            .workspace
            .session
            .as_ref()
            .is_some_and(|session| session.refresh_token == refresh_token)
        {
            return;
        }
        self.workspace.profile = profile;
        self.retain_images();
        self.persist_cache();
    }

    pub(super) fn handle_subscriptions(
        &mut self,
        result: Result<Vec<Subscription>, String>,
        ctx: &egui::Context,
    ) {
        self.work.end();
        let refresh = self.work.take_feed_refresh() || result.is_ok();
        match result {
            Ok(items) => {
                self.workspace.subscriptions = items;
                self.workspace.subscriptions_imported = true;
                if self.workspace.prune_selection() {
                    self.cancel_feed();
                    self.workspace.videos.clear();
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
        self.work.end();
        self.reset_account();
        self.close_player();
        self.page = Page::Login;
        self.settings_open = false;
        self.profile_open = false;
        self.cleanup_pending = outcome.cleanup_pending();
        self.notice = None;
        match outcome.message() {
            Some(message) => self.set_status(Status::Error, message),
            None => {
                self.error = None;
                logging::info("account signed_out local_data=cleared");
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
                self.workspace.client = Some(credentials.client);
                if !credentials.refresh_token.is_empty() {
                    self.workspace.session = Some(Session::new(credentials.refresh_token));
                    self.page = Page::Feed;
                }
            }
            Ok(None) => {}
            Err(error) => self.set_status(
                Status::Error,
                format!("Could not read saved sign-in: {}", text::storage(&error)),
            ),
        }
        if self.workspace.client.is_none() {
            match discover_client() {
                Ok(client) => self.workspace.client = client,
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
        if self.workspace.restore(state) {
            self.page = Page::Feed;
        }
    }

    pub(super) fn local_state(&self) -> LocalState {
        self.workspace.local_state()
    }

    pub(super) fn persist_cache(&mut self) {
        let Some(path) = self.state_path.clone() else {
            return;
        };
        self.persistence.save(path, self.local_state());
        #[cfg(test)]
        self.persistence.quiesce();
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
        self.workspace.reset_account();
        self.images = images::ImageCache::default();
        self.work.clear_feed_refresh();
    }

    pub(super) fn login(&mut self, ctx: &egui::Context) {
        let Some(client) = self.workspace.client.clone() else {
            self.set_status(Status::Error, "OAuth client configuration is unavailable.");
            return;
        };
        if self.busy() {
            return;
        }
        self.cancel_feed();
        let tx = self.work.begin(ActiveJob::Login);
        self.error = None;
        self.work.clear_feed_refresh();
        if let Some(worker) = self.services.login_worker.clone() {
            self.set_status(Status::Notice, "Opening Google sign-in in your browser…");
            worker(client, tx);
            return;
        }
        #[cfg(windows)]
        self.set_status(Status::Notice, "Opening Google sign-in…");
        #[cfg(not(windows))]
        self.set_status(Status::Notice, "Opening Google sign-in in your browser…");
        match crate::feed::auth::begin_login(&client) {
            Ok((pending, url)) => {
                self.work.login_url = Some(url.clone());
                #[cfg(windows)]
                {
                    let cancel = super::CancelToken::new();
                    let flag = cancel.shared();
                    self.cookies.login = Some(cancel);
                    self.begin_session(super::SessionKind::Login, url, None);
                    spawn_login_web(ctx, client, pending, tx, flag);
                }
                #[cfg(not(windows))]
                spawn_login(ctx, client, pending, url, tx);
            }
            Err(error) => {
                self.work.end();
                self.notice = None;
                self.set_status(Status::Error, text::feed(&error));
            }
        }
    }

    pub(super) fn load_profile(&mut self, ctx: &egui::Context) {
        let (Some(client), Some(session)) = (
            self.workspace.client.clone(),
            self.workspace.session.clone(),
        ) else {
            return;
        };
        let tx = self.work.begin_profile();
        spawn_profile(client, session, tx, ctx.clone());
    }

    pub(super) fn load_subscriptions_with_access(
        &mut self,
        access_token: String,
        ctx: &egui::Context,
    ) {
        self.cancel_feed();
        let tx = self.work.begin(ActiveJob::Subscriptions);
        spawn_subscriptions_with_access(access_token, tx, ctx.clone());
    }

    pub(super) fn load_subscriptions(&mut self, ctx: &egui::Context) {
        let Some(session) = self.workspace.session.clone() else {
            self.set_status(Status::Error, "Sign in to refresh your subscriptions.");
            return;
        };
        if self.busy() {
            return;
        }
        let Some(client) = self.workspace.client.clone() else {
            self.set_status(
                Status::Error,
                "OAuth client is unavailable. Please sign in again.",
            );
            return;
        };
        self.cancel_feed();
        let tx = self.work.begin(ActiveJob::Subscriptions);
        match &self.services.subscription_worker {
            Some(worker) => worker(client, session, tx, ctx.clone()),
            None => spawn_subscriptions(client, session, tx, ctx.clone()),
        }
    }

    pub(super) fn logout(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let refresh = self
            .workspace
            .session
            .as_ref()
            .map(|session| session.refresh_token.clone());
        self.start_logout(ctx, refresh);
    }

    pub(super) fn start_logout(&mut self, ctx: &egui::Context, refresh: Option<String>) {
        self.cancel_feed();
        self.close_player();
        self.persistence.quiesce();
        self.profile_open = false;
        self.reset_account();
        self.reset_preferences(ctx);
        let tx = self.work.begin(ActiveJob::Logout);
        self.error = None;
        self.set_status(Status::Notice, "Signing out and clearing local data…");
        spawn_logout(
            ctx,
            refresh,
            self.state_path.clone().unwrap_or_default(),
            tx,
        );
    }

    pub(super) fn reset_preferences(&mut self, ctx: &egui::Context) {
        self.preferences = Preferences::default();
        self.preference_error = None;
        apply_theme(ctx, self.preferences.theme);
        self.clear_presence();
        self.reset_time_limit();
        #[cfg(windows)]
        {
            self.cookies = super::CookieState::default();
        }
    }
}

#[cfg(windows)]
fn spawn_login_web(
    ctx: &egui::Context,
    client: OAuthClient,
    pending: crate::feed::auth::PendingLogin,
    tx: Sender<Event>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    spawn_worker(ctx, move || {
        let result = pending
            .wait(&client, Some(&cancel))
            .map_err(|error| text::feed(&error))
            .and_then(|(session, access_token)| {
                if cancel.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(text::feed(&crate::feed::FeedError::SignInCancelled));
                }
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

#[cfg(not(windows))]
fn spawn_login(
    ctx: &egui::Context,
    client: OAuthClient,
    pending: crate::feed::auth::PendingLogin,
    url: String,
    tx: Sender<Event>,
) {
    spawn_worker(ctx, move || {
        let result = crate::feed::auth::open_in_browser(&url)
            .and_then(|()| pending.wait(&client, None))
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
    tx: Sender<Event>,
) {
    spawn_worker(ctx, move || {
        let outcome = run_logout(
            refresh_token.as_deref(),
            revoke_token,
            || {
                clear_local_data(&state_path)?;
                #[cfg(windows)]
                crate::cookies::session::forget()?;
                Ok(())
            },
            delete_credentials,
        );
        let _ = tx.send(Event::LoggedOut(outcome));
    });
}
