#![cfg(windows)]

use super::{
    spawn_worker, text, CancelToken, CookieCheck, CookieStatus, FeedlessApp, Job, Page,
    SessionKind, SessionState, Status, Video,
};
use crate::{
    cookies::session::{ChromeCommand, SnapshotError, View, ViewEvent, ViewStyle, HOME},
    data::preferences::CookieSource,
    platform::logging,
};
use eframe::egui;
use std::{
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::{Duration, Instant},
};

impl FeedlessApp {
    pub(super) fn has_session_profile(&self) -> bool {
        self.session_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|directory| directory.join("web-session"))
            .is_some_and(|directory| directory.is_dir())
    }

    pub(super) fn session_visible(&self) -> bool {
        self.cookies
            .session
            .as_ref()
            .is_some_and(|session| session.kind.is_visible())
    }

    pub(super) fn begin_session(
        &mut self,
        kind: SessionKind,
        url: impl Into<String>,
        pending_video: Option<Video>,
    ) {
        if self.cookies.session.is_some() {
            return;
        }
        if kind == SessionKind::Refresh {
            self.cookies.status = CookieStatus::Checking;
            self.cookies.check_error = None;
        }
        self.cookies.session = Some(SessionState::new(kind, url, pending_video));
    }

    pub(super) fn session_navigate(&mut self, url: &str) {
        let Some(session) = self.cookies.session.as_mut() else {
            return;
        };
        session.url = url.to_owned();
        session.error = None;
        if let Some(view) = &session.view {
            if view.load(url).is_err() {
                session.error = Some(text::cookie_failure(SnapshotError::Unavailable));
            }
        }
    }

    pub(super) fn start_connect(&mut self, ctx: &egui::Context) {
        self.begin_session(SessionKind::Connect, HOME, None);
        ctx.request_repaint();
    }

    pub(super) fn cancel_session(&mut self, ctx: &egui::Context) {
        let Some(session) = self.cookies.session.take() else {
            return;
        };
        if session.kind == SessionKind::Login {
            self.cookies.login = None;
            self.work.end();
            self.notice = None;
        }
        if session.kind == SessionKind::Connect {
            self.start_cookie_check(ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn request_playback_session(&mut self, ctx: &egui::Context) {
        let video = self.playing().cloned();
        if self.cookies.session.is_some() {
            return;
        }
        if self.has_session_profile() {
            self.begin_session(SessionKind::Playback, "about:blank", video);
        } else {
            self.begin_session(SessionKind::Connect, HOME, video);
        }
        ctx.request_repaint();
    }

    pub(super) fn reload_cookie_status(&mut self, ctx: &egui::Context) {
        if self.cookies.check.is_some() || self.cookies.session.is_some() {
            return;
        }
        if self.workspace.session.is_some() && self.has_session_profile() {
            self.begin_session(SessionKind::Refresh, "about:blank", None);
            ctx.request_repaint();
        } else {
            self.start_cookie_check(ctx);
        }
    }

    pub(super) fn start_cookie_check(&mut self, ctx: &egui::Context) {
        if self.cookies.check.is_some() {
            return;
        }
        let session_path = self.session_path.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        self.cookies.status = CookieStatus::Checking;
        self.cookies.check_error = None;
        spawn_worker(ctx, move || {
            let _ = tx.send(cookie_connection(&session_path, &flag));
        });
        self.cookies.check = Some(CookieCheck::new(cancel, result));
    }

    pub(super) fn poll_cookie_check(&mut self) {
        let Some((result, cancelled)) =
            Job::finish(&mut self.cookies.check, || Err(SnapshotError::Unavailable))
        else {
            return;
        };
        if cancelled {
            self.cookies.status = CookieStatus::Unknown;
            return;
        }
        match result {
            Ok(()) => {
                self.cookies.status = CookieStatus::SavedSession;
                self.cookies.check_error = None;
            }
            Err(failure) => {
                self.cookies.status = CookieStatus::NotConnected;
                self.cookies.check_error = Some(text::cookie_failure(failure));
            }
        }
    }

    pub(super) fn poll_session(&mut self, ctx: &egui::Context) {
        let stored = self.cookies.session.as_mut().and_then(|session| {
            session
                .store
                .as_mut()
                .and_then(|job| job.take_reply(|| Err(SnapshotError::Unavailable)))
        });
        if let Some(result) = stored {
            if let Some(session) = self.cookies.session.as_mut() {
                session.store = None;
            }
            match result {
                Ok(()) => self.finish_session_connected(ctx),
                Err(error) => self.fail_snapshot(error, ctx),
            }
            return;
        }
        let expired = self.cookies.session.as_ref().is_some_and(|session| {
            session.cookies_pending
                && session
                    .requested_at
                    .is_some_and(|at| at.elapsed() > Duration::from_secs(15))
        });
        if expired {
            self.fail_snapshot(SnapshotError::Unavailable, ctx);
        }
    }

    pub(super) fn sync_session(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(kind) = self.cookies.session.as_ref().map(|session| session.kind) else {
            return;
        };
        let closed = self
            .cookies
            .session
            .as_ref()
            .is_some_and(|session| session.view.as_ref().is_some_and(View::close_requested));
        if closed {
            self.cancel_session(ctx);
            return;
        }
        let needs_view = self
            .cookies
            .session
            .as_ref()
            .is_some_and(|session| session.view.is_none());
        if needs_view {
            let palette = self.preferences.theme.palette();
            let style = ViewStyle {
                background: (
                    palette.background.r(),
                    palette.background.g(),
                    palette.background.b(),
                ),
                dark: palette.dark,
            };
            let url = self
                .cookies
                .session
                .as_ref()
                .map(|session| session.url.clone())
                .unwrap_or_default();
            let repaint = ctx.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || repaint.request_repaint());
            let created = if kind.is_visible() {
                let title = match kind {
                    SessionKind::Login => "Sign in with Google",
                    _ => "Sign in to YouTube",
                };
                View::new_window(frame, title, &url, style, wake)
            } else {
                View::new_child(frame, &url, style, wake)
            };
            match created {
                Ok(view) => {
                    let Some(session) = self.cookies.session.as_mut() else {
                        return;
                    };
                    session.view = Some(view);
                    if !kind.is_visible() {
                        session.cookies_pending = true;
                        session.requested_at = Some(Instant::now());
                        let fetched = session.view.as_ref().unwrap().fetch_cookies();
                        if let Err(error) = fetched {
                            self.fail_session(error, ctx);
                            return;
                        }
                    }
                }
                Err(error) => {
                    self.fail_session(error, ctx);
                    return;
                }
            }
        }
        if let Some(view) = self.session_view() {
            view.probe_toolbar();
        }
        let events = self
            .cookies
            .session
            .as_ref()
            .and_then(|session| session.view.as_ref())
            .map(View::events)
            .unwrap_or_default();
        for event in events {
            if self.cookies.session.as_ref().map(|session| session.kind) != Some(kind) {
                break;
            }
            match event {
                ViewEvent::Started(url) => {
                    if let Some(view) = self.session_view() {
                        view.set_address(&url);
                        view.refresh_chrome();
                    }
                }
                ViewEvent::Loaded(url) => {
                    if let Some(view) = self.session_view() {
                        view.set_address(&url);
                        view.refresh_chrome();
                    }
                    self.session_loaded(url, ctx);
                }
                ViewEvent::ToolbarReady => {
                    if let Some(view) = self.session_view() {
                        view.toolbar_ready();
                    }
                }
                ViewEvent::Chrome(command) => {
                    if let Some(view) = self.session_view() {
                        match command {
                            ChromeCommand::Back
                            | ChromeCommand::Forward
                            | ChromeCommand::Reload => {
                                view.command(command);
                                view.refresh_chrome();
                            }
                        }
                    }
                }
                ViewEvent::Cookies(result) => self.session_cookies(result, ctx),
            }
        }
    }

    fn session_view(&self) -> Option<&View> {
        self.cookies
            .session
            .as_ref()
            .and_then(|session| session.view.as_ref())
    }

    fn session_loaded(&mut self, url: String, ctx: &egui::Context) {
        if !crate::cookies::session::is_youtube_page(&url) {
            return;
        }
        let ready = self
            .cookies
            .session
            .as_ref()
            .is_some_and(|session| !session.cookies_pending && session.store.is_none());
        if !ready {
            return;
        }
        if self
            .cookies
            .session
            .as_ref()
            .is_some_and(|session| session.kind == SessionKind::Login)
            && self.workspace.session.is_none()
        {
            return;
        }
        let Some(session) = self.cookies.session.as_mut() else {
            return;
        };
        session.error = None;
        session.cookies_pending = true;
        session.requested_at = Some(Instant::now());
        let Some(view) = session.view.as_ref() else {
            return;
        };
        let result = view.fetch_cookies();
        if let Err(error) = result {
            self.session_cookies(Err(error), ctx);
        }
    }

    pub(super) fn session_cookies(
        &mut self,
        result: Result<Vec<crate::cookies::session::Cookie>, SnapshotError>,
        ctx: &egui::Context,
    ) {
        let Some(session) = self.cookies.session.as_mut() else {
            return;
        };
        session.cookies_pending = false;
        session.requested_at = None;
        if session.store.is_some() {
            return;
        }
        let snapshot = result.and_then(|cookies| {
            crate::cookies::session::serialize(&cookies, crate::cookies::session::now())
        });
        match snapshot {
            Ok(bytes) => self.store_session(ctx, bytes),
            Err(error) => self.fail_snapshot(error, ctx),
        }
    }

    fn store_session(&mut self, ctx: &egui::Context, bytes: Vec<u8>) {
        let session_path = self.session_path.clone();
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        let Some(session) = self.cookies.session.as_mut() else {
            return;
        };
        if session.store.is_some() {
            return;
        }
        session.store = Some(Job::new(cancel, result));
        spawn_worker(ctx, move || {
            let outcome = match session_path.as_deref() {
                Some(path) => crate::cookies::cache::store(path, &bytes, Some(&flag))
                    .map_err(|_| SnapshotError::Storage),
                None => Err(SnapshotError::Storage),
            };
            let _ = tx.send(outcome);
        });
    }

    fn finish_session_connected(&mut self, ctx: &egui::Context) {
        let Some(session) = self.cookies.session.take() else {
            return;
        };
        self.cookies.status = CookieStatus::Connected;
        self.cookies.check_error = None;
        if self.preferences.cookies != CookieSource::ConnectedBrowser {
            self.preferences.cookies = CookieSource::ConnectedBrowser;
            self.save_preferences();
        }
        logging::debug("connected the in-app YouTube session");
        if let Some(video) = session.pending_video {
            let current = self.page == Page::Player
                && self
                    .playing()
                    .is_some_and(|playing| playing.video_id == video.video_id);
            if current {
                self.open_video(&video, ctx);
            }
        }
        ctx.request_repaint();
    }

    fn fail_snapshot(&mut self, error: SnapshotError, ctx: &egui::Context) {
        let Some(session) = self.cookies.session.as_mut() else {
            return;
        };
        session.store = None;
        session.cookies_pending = false;
        session.requested_at = None;
        match session.kind {
            SessionKind::Login | SessionKind::Connect => {
                session.error = Some(text::cookie_failure(error));
            }
            SessionKind::Refresh | SessionKind::Playback => {
                logging::debug(format!("in-app YouTube session snapshot failed: {error:?}"));
                if error == SnapshotError::Storage {
                    if let Some(session) = self.cookies.session.take() {
                        if session.kind == SessionKind::Playback {
                            self.set_status(Status::Error, text::cookie_failure(error));
                        }
                    }
                    self.start_cookie_check(ctx);
                } else {
                    let pending = self
                        .cookies
                        .session
                        .take()
                        .and_then(|session| session.pending_video);
                    match pending {
                        Some(video) => {
                            self.begin_session(SessionKind::Connect, HOME, Some(video));
                        }
                        None => self.start_cookie_check(ctx),
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    fn fail_session(&mut self, error: SnapshotError, ctx: &egui::Context) {
        let Some(session) = self.cookies.session.take() else {
            return;
        };
        let message = text::cookie_failure(error);
        match session.kind {
            SessionKind::Login => {
                self.cookies.login = None;
                self.work.end();
                self.notice = None;
                self.set_status(Status::Error, message);
                self.start_cookie_check(ctx);
            }
            SessionKind::Connect | SessionKind::Playback => {
                self.set_status(Status::Error, message);
                self.start_cookie_check(ctx);
            }
            SessionKind::Refresh => {
                logging::debug(format!("in-app YouTube view unavailable: {error:?}"));
                self.start_cookie_check(ctx);
            }
        }
        ctx.request_repaint();
    }
}

fn cookie_connection(
    session_path: &Option<std::path::PathBuf>,
    cancel: &AtomicBool,
) -> Result<(), SnapshotError> {
    session_path
        .as_deref()
        .filter(|path| crate::cookies::cache::has_valid(path, Some(cancel)))
        .map(|_| ())
        .ok_or(SnapshotError::SignInRequired)
}
