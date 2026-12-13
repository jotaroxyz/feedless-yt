//! browser connector setup, connection probes, and the remembered session.

use super::{
    spawn_worker, text, CancelToken, CookieCheck, CookieRefresh, CookieSetup, CookieStatus,
    FeedlessApp, Job, Status,
};
use crate::{data::preferences, platform::logging};
use eframe::egui;
use std::sync::{atomic::AtomicBool, mpsc};

impl FeedlessApp {
    #[cfg(windows)]
    pub(super) fn connect_browser(&mut self, ctx: &egui::Context) {
        if self.cookies.setup.is_some() {
            return;
        }
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        spawn_worker(ctx, move || {
            let result = crate::cookies::bridge::install_and_open(&flag)
                .map(|()| text::COOKIE_SETUP_COMPLETE.to_owned())
                .map_err(|error| text::cookie(&error));
            let _ = tx.send(result);
        });
        self.cookies.setup = Some(CookieSetup::new(cancel, result));
    }

    #[cfg(windows)]
    pub(super) fn poll_cookie_setup(&mut self) {
        let Some((result, cancelled)) = Job::finish(&mut self.cookies.setup, || {
            Err("Browser connector setup stopped; use Connect browser to retry".into())
        }) else {
            return;
        };
        if cancelled {
            return;
        }
        match result {
            Ok(status) => {
                self.preferences.cookies = preferences::CookieSource::ConnectedBrowser;
                self.save_preferences();
                self.set_status(Status::Notice, status);
                // the extension still has to be loaded by hand; probe again.
                self.cookies.status = CookieStatus::Unknown;
                self.cookies.check_error = None;
            }
            Err(error) => self.set_status(Status::Error, error),
        }
    }

    #[cfg(windows)]
    pub(super) fn cookie_popup_open(&self) -> bool {
        self.cookies.popup_forced || !self.preferences.cookie_setup_completed
    }

    #[cfg(windows)]
    pub(super) fn complete_cookie_setup(&mut self) {
        self.cookies.popup_forced = false;
        self.preferences.cookie_setup_completed = true;
        self.preferences.cookies = preferences::CookieSource::ConnectedBrowser;
        self.save_preferences();
    }

    /// Reload (Settings refresh icon / popup Check): a valid saved
    /// session is itself a connection, so validate the cache first and
    /// only probe the live connector on a miss.
    #[cfg(windows)]
    pub(super) fn reload_cookie_status(&mut self, ctx: &egui::Context) {
        if self.cookies.check.is_some() {
            return;
        }
        // the UI thread owns this call, so there is no cancellation to observe.
        if crate::cookies::cache::has_valid(None) {
            self.cookies.status = CookieStatus::SavedSession;
            self.cookies.check_error = None;
            return;
        }
        self.start_cookie_check(ctx);
    }

    #[cfg(windows)]
    pub(super) fn start_cookie_check(&mut self, ctx: &egui::Context) {
        if self.cookies.check.is_some() {
            return;
        }
        let checker = self.services.cookie_checker.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        self.cookies.status = CookieStatus::Checking;
        self.cookies.check_error = None;
        spawn_worker(ctx, move || {
            let result = match &checker {
                Some(checker) => checker(&flag),
                None => crate::cookies::bridge::snapshot_result(&flag),
            };
            let _ = tx.send(result);
        });
        self.cookies.check = Some(CookieCheck::new(cancel, result));
    }

    /// One-time refresh at startup: only when the default browser is
    /// already running do we ask the connector for a fresh snapshot and
    /// replace the remembered session. Never launches the browser and
    /// never touches the status indicator.
    #[cfg(windows)]
    pub(super) fn start_cookie_refresh(&mut self, ctx: &egui::Context) {
        if self.cookies.refresh.is_some() || self.cookies.check.is_some() {
            return;
        }
        let refresher = self.services.cookie_refresher.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        spawn_worker(ctx, move || {
            let result = match &refresher {
                Some(refresher) => refresher(&flag),
                None => default_cookie_snapshot(&flag),
            };
            let _ = tx.send(result);
        });
        self.cookies.refresh = Some(CookieRefresh::new(cancel, result));
    }

    #[cfg(windows)]
    pub(super) fn poll_cookie_refresh(&mut self) {
        let Some((result, cancelled)) = Job::finish(&mut self.cookies.refresh, || Ok(None)) else {
            return;
        };
        if cancelled {
            return;
        }
        if let Ok(Some(bytes)) = result {
            if crate::cookies::cache::store(&bytes, None).is_ok() {
                logging::debug("refreshed the remembered browser session at startup");
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn poll_cookie_check(&mut self) {
        let Some((result, cancelled)) = Job::finish(&mut self.cookies.check, || {
            Err(crate::cookies::bridge::Failure::Disconnected)
        }) else {
            return;
        };
        if cancelled {
            self.cookies.status = CookieStatus::Unknown;
            return;
        }
        match result {
            Ok(bytes) => {
                self.cookies.status = CookieStatus::Connected;
                self.cookies.check_error = None;
                // the successful probe is the one-time setup extract:
                // remember it so playback no longer needs the browser.
                if crate::cookies::cache::store(&bytes, None).is_ok() {
                    logging::debug("remembered the browser session from setup");
                }
            }
            Err(failure) => {
                if crate::cookies::cache::has_valid(None) {
                    self.cookies.status = CookieStatus::SavedSession;
                    self.cookies.check_error = None;
                } else {
                    self.cookies.status = CookieStatus::NotConnected;
                    self.cookies.check_error = Some(text::cookie_failure(failure));
                }
            }
        }
    }
}

#[cfg(windows)]
fn default_cookie_snapshot(
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
    if !crate::cookies::bridge::default_browser_running(cancel) {
        return Ok(None);
    }
    crate::cookies::bridge::snapshot_result(cancel).map(Some)
}
