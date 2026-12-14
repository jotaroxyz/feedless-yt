use super::{
    spawn_worker, text, CancelToken, CookieCheck, CookieConnection, CookieRefresh, CookieSetup,
    CookieStatus, FeedlessApp, Job, Status,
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
                self.cookies.status = CookieStatus::Unknown;
                self.cookies.check_error = None;
            }
            Err(error) => self.set_status(Status::Error, error),
        }
    }

    #[cfg(windows)]
    pub(super) fn cookie_popup_open(&self) -> bool {
        self.workspace.session.is_some()
            && (self.cookies.popup_forced || !self.preferences.cookie_setup_completed)
    }

    #[cfg(windows)]
    pub(super) fn complete_cookie_setup(&mut self) {
        self.cookies.popup_forced = false;
        self.preferences.cookie_setup_completed = true;
        self.preferences.cookies = preferences::CookieSource::ConnectedBrowser;
        self.save_preferences();
    }

    #[cfg(windows)]
    pub(super) fn reload_cookie_status(&mut self, ctx: &egui::Context) {
        self.start_cookie_check(ctx, true);
    }

    #[cfg(windows)]
    pub(super) fn start_cookie_check(&mut self, ctx: &egui::Context, cache_first: bool) {
        if self.cookies.check.is_some() {
            return;
        }
        let checker = self.services.cookie_checker.clone();
        let session_path = self.session_path.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        self.cookies.status = CookieStatus::Checking;
        self.cookies.check_error = None;
        spawn_worker(ctx, move || {
            let result = cookie_connection(&checker, &session_path, cache_first, &flag);
            let _ = tx.send(result);
        });
        self.cookies.check = Some(CookieCheck::new(cancel, result));
    }

    #[cfg(windows)]
    pub(super) fn start_cookie_refresh(&mut self, ctx: &egui::Context) {
        if self.cookies.refresh.is_some() || self.cookies.check.is_some() {
            return;
        }
        let refresher = self.services.cookie_refresher.clone();
        let session_path = self.session_path.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        spawn_worker(ctx, move || {
            let result = match &refresher {
                Some(refresher) => refresher(&flag),
                None => default_cookie_snapshot(&flag),
            };
            if let Ok(Some(bytes)) = &result {
                remember_session(&session_path, bytes, &flag);
            }
            let _ = tx.send(());
        });
        self.cookies.refresh = Some(CookieRefresh::new(cancel, result));
    }

    #[cfg(windows)]
    pub(super) fn poll_cookie_refresh(&mut self) {
        let _ = Job::finish(&mut self.cookies.refresh, || ());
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
            Ok(CookieConnection::Connected) => {
                self.cookies.status = CookieStatus::Connected;
                self.cookies.check_error = None;
            }
            Ok(CookieConnection::SavedSession) => {
                self.cookies.status = CookieStatus::SavedSession;
                self.cookies.check_error = None;
            }
            Err(failure) => {
                self.cookies.status = CookieStatus::NotConnected;
                self.cookies.check_error = Some(text::cookie_failure(failure));
            }
        }
    }
}

#[cfg(windows)]
fn cookie_connection(
    checker: &Option<super::CookieChecker>,
    session_path: &Option<std::path::PathBuf>,
    cache_first: bool,
    cancel: &AtomicBool,
) -> Result<super::CookieConnection, crate::cookies::bridge::Failure> {
    let cached = || {
        session_path
            .as_deref()
            .is_some_and(|path| crate::cookies::cache::has_valid(path, Some(cancel)))
    };
    if cache_first && cached() {
        return Ok(super::CookieConnection::SavedSession);
    }
    let result = match checker {
        Some(checker) => checker(cancel),
        None => crate::cookies::bridge::snapshot_result(cancel),
    };
    match result {
        Ok(bytes) => {
            remember_session(session_path, &bytes, cancel);
            Ok(super::CookieConnection::Connected)
        }
        Err(_) if cached() => Ok(super::CookieConnection::SavedSession),
        Err(failure) => Err(failure),
    }
}

#[cfg(windows)]
fn remember_session(session_path: &Option<std::path::PathBuf>, bytes: &[u8], cancel: &AtomicBool) {
    let Some(path) = session_path.as_deref() else {
        return;
    };
    if crate::cookies::cache::store(path, bytes, Some(cancel)).is_ok() {
        logging::debug("remembered the browser session");
    }
}

#[cfg(windows)]
fn default_cookie_snapshot(
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
    if !crate::cookies::bridge::connector_browser_running(cancel) {
        return Ok(None);
    }
    crate::cookies::bridge::snapshot_result(cancel).map(Some)
}
