#[cfg(target_os = "windows")]
use crate::playback::player;
use crate::{
    data::{
        model::{
            merge_video_metadata, same_selection, Profile, Subscription, Video, VideoMetadata,
            WatchProgress,
        },
        preferences::Preferences,
    },
    design::{images, theme::configure_ui},
    feed::{
        auth::{OAuthClient, Session},
        rss,
    },
    platform::{
        logging,
        storage::{discover_client, load_credentials, load_state, state_path},
    },
    playback::stream,
};
use anyhow::Result;
use eframe::egui;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

mod account;
#[cfg(windows)]
mod cookies;
mod feed;
mod format;
mod playback;
mod popup;
mod presence;
mod ui;

pub const HEADER_HEIGHT: f32 = 64.0;

/// Cooperative cancellation shared with a worker thread. Dropping the token
/// cancels; `shared` hands the same flag to the thread, whose late results
/// stay rejectable by reading it after this side is gone.
#[derive(Debug, Default)]
struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    fn new() -> Self {
        Self::default()
    }

    /// never cancelled: for synchronous work that takes a flag but cannot be
    /// interrupted.
    #[cfg(windows)]
    fn inert() -> Self {
        Self::new()
    }

    fn shared(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }

    #[cfg(windows)]
    fn flag(&self) -> &AtomicBool {
        &self.flag
    }

    fn shares(&self, flag: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.flag, flag)
    }

    #[cfg(windows)]
    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }
}

impl Drop for CancelToken {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Cancels the running feed when the current owner is dropped.
#[derive(Debug)]
struct FeedOwnerHandle {
    cancellation: CancelToken,
}

impl FeedOwnerHandle {
    fn new() -> Self {
        Self {
            cancellation: CancelToken::new(),
        }
    }

    fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancellation.shared()
    }
}

/// One-shot worker result plus the cancel flag shared with its thread;
/// dropping the job cancels the worker.
#[cfg(windows)]
#[derive(Debug)]
struct Job<T> {
    cancel: CancelToken,
    result: Receiver<T>,
}

#[cfg(windows)]
impl<T> Job<T> {
    fn new(cancel: CancelToken, result: Receiver<T>) -> Self {
        Self { cancel, result }
    }

    /// `Some((value, cancelled))` once the worker replied, taking the job out
    /// of `slot`; `None` leaves a still-running job in place. A worker that
    /// stopped without replying yields `disconnected()`.
    fn finish(slot: &mut Option<Self>, disconnected: impl FnOnce() -> T) -> Option<(T, bool)> {
        let job = slot.take()?;
        let value = match job.result.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Disconnected) => Some(disconnected()),
            Err(mpsc::TryRecvError::Empty) => None,
        };
        let Some(value) = value else {
            *slot = Some(job);
            return None;
        };
        Some((value, job.cancel.is_cancelled()))
    }
}

#[derive(Debug)]
enum Event {
    LoggedIn(Result<(Session, String), String>),
    Profile {
        refresh_token: String,
        result: Result<Profile, String>,
    },
    Subscriptions(Result<Vec<Subscription>, String>),
    Feed {
        owner: Arc<AtomicBool>,
        result: Result<(rss::FeedResult, Vec<String>), String>,
    },
    Enriched {
        owner: Arc<AtomicBool>,
        selected: Vec<String>,
        videos: Vec<VideoMetadata>,
    },
    LoggedOut(LogoutOutcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveJob {
    Login,
    Subscriptions,
    Feed,
    Logout,
}

#[derive(Debug, Default)]
struct LogoutOutcome {
    remote_error: Option<String>,
    cache_error: Option<String>,
    credential_error: Option<String>,
}

impl LogoutOutcome {
    fn cleanup_pending(&self) -> bool {
        self.cache_error.is_some() || self.credential_error.is_some()
    }

    fn message(&self) -> Option<String> {
        let errors: Vec<_> = [
            self.remote_error.as_deref(),
            self.cache_error.as_deref(),
            self.credential_error.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!errors.is_empty()).then(|| errors.join("\n"))
    }
}

// Worker-spawn seam: each `FeedlessApp` field below is `None` in
// production, which selects the real `spawn_*`/`snapshot_result` worker;
// tests install a boxed fake instead. The fields are unconditional so
// production and test code paths are identical.
type SubscriptionWorker =
    Arc<dyn Fn(OAuthClient, Session, Sender<Event>, egui::Context) + Send + Sync>;

type LoginWorker = Arc<dyn Fn(OAuthClient, Sender<Event>) + Send + Sync>;

#[cfg(windows)]
type CookieChecker =
    Arc<dyn Fn(&AtomicBool) -> Result<Vec<u8>, crate::cookies::bridge::Failure> + Send + Sync>;

#[cfg(windows)]
type CookieRefresher = Arc<
    dyn Fn(&AtomicBool) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> + Send + Sync,
>;

struct PlaybackState {
    cancel: CancelToken,
    result: Option<Receiver<Result<stream::Media, String>>>,
    media: Option<stream::Media>,
    subscriber_count: Option<u64>,
    fullscreen: bool,
    last_progress_save: Option<Instant>,
    progress_anchor: Option<crate::platform::presence::Anchor>,
    started_ms: i64,
}

impl PlaybackState {
    fn stop(&mut self) {
        self.progress_anchor = None;
        self.cancel.cancel();
        self.result = None;
        if let Some(media) = self.media.take() {
            // upstream reads can take time to cancel; never join them on the UI thread.
            thread::spawn(move || drop(media));
        }
    }
}

impl Drop for PlaybackState {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
type CookieSetup = Job<Result<String, String>>;

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CookieStatus {
    #[default]
    Unknown,
    Checking,
    Connected,
    SavedSession,
    NotConnected,
}

#[cfg(windows)]
type CookieCheck = Job<Result<Vec<u8>, crate::cookies::bridge::Failure>>;

#[cfg(windows)]
type CookieRefresh = Job<Result<Option<Vec<u8>>, crate::cookies::bridge::Failure>>;

#[derive(Default)]
pub struct FeedlessApp {
    /// kept for workers whose child-UI entry points receive no context
    /// (login/logout); it is only used to request repaints.
    ctx: egui::Context,
    client: Option<OAuthClient>,
    session: Option<Session>,
    profile: Profile,
    images: images::ImageCache,
    header_logo: Option<egui::TextureHandle>,
    playing: Option<Video>,
    /// full-page Watch history replaces the feed grid while set (and no
    /// video is playing); the header brand returns to the feed.
    watch_history_open: bool,
    playback: Option<PlaybackState>,
    player_bounds: Option<egui::Rect>,
    #[cfg(target_os = "windows")]
    player: Option<player::Player>,
    subscriptions: Vec<Subscription>,
    subscriptions_imported: bool,
    selected_channels: HashSet<String>,
    videos: Vec<Video>,
    watch_history: Vec<Video>,
    watch_progress: BTreeMap<String, WatchProgress>,
    event_rx: Option<Receiver<Event>>,
    profile_rx: Option<Receiver<Event>>,
    screen: Screen,
    error: Option<String>,
    preference_error: Option<String>,
    notice: Option<String>,
    profile_open: bool,
    #[cfg(target_os = "windows")]
    profile_popup_rect: Option<egui::Rect>,
    settings_open: bool,
    settings_visibility: f32,
    subscription_worker: Option<SubscriptionWorker>,
    #[cfg(windows)]
    cookie_checker: Option<CookieChecker>,
    #[cfg(windows)]
    cookie_refresher: Option<CookieRefresher>,
    #[cfg(windows)]
    cookie_refresh: Option<CookieRefresh>,
    #[cfg(windows)]
    cookie_popup_forced: bool,
    #[cfg(windows)]
    cookie_status: CookieStatus,
    #[cfg(windows)]
    cookie_check: Option<CookieCheck>,
    #[cfg(windows)]
    cookie_check_error: Option<String>,
    login_worker: Option<LoginWorker>,
    active_job: Option<ActiveJob>,
    pending_feed_refresh: bool,
    state_path: Option<PathBuf>,
    preferences: Preferences,
    presence: Option<crate::platform::presence::Handle>,
    presence_app_id: Option<String>,
    presence_id_missing_logged: bool,
    presence_discovery_at: Option<Instant>,
    presence_last: Option<crate::platform::presence::Activity>,
    presence_last_at: Option<Instant>,
    presence_main_since_ms: Option<i64>,
    presence_was_playing: bool,
    last_input_at: Option<Instant>,
    #[cfg(windows)]
    cookie_setup: Option<CookieSetup>,
    cleanup_pending: bool,
    feed_owner: Option<FeedOwnerHandle>,
    metadata_gate: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Screen {
    #[default]
    Login,
    Feed,
}

/// Native monitor size in physical pixels: egui reports the monitor in
/// points, so scale by the current pixels-per-point.
fn monitor_pixels(ctx: &egui::Context) -> Option<(u32, u32)> {
    let scale = ctx.pixels_per_point();
    ctx.input(|input| input.viewport().monitor_size)
        .and_then(|monitor| {
            let to_pixels = |value: f32| {
                if value > 0.0 && scale > 0.0 {
                    Some((value * scale).round().clamp(1.0, 16384.0) as u32)
                } else {
                    None
                }
            };
            Some((to_pixels(monitor.x)?, to_pixels(monitor.y)?))
        })
}

/// Destination of a user-facing message; each field renders in its own
/// alert.
#[derive(Clone, Copy)]
enum Status {
    /// app error (`error`)
    Error,
    /// informational status (`notice`)
    Notice,
    /// error about preferences (`preference_error`)
    PreferenceError,
}

impl FeedlessApp {
    /// user-facing status that is also recorded in the session log.
    fn set_status(&mut self, status: Status, message: impl Into<String>) {
        let message = message.into();
        let slot = match status {
            Status::Error => {
                logging::error(&message);
                &mut self.error
            }
            Status::Notice => {
                logging::info(&message);
                &mut self.notice
            }
            Status::PreferenceError => {
                logging::error(&message);
                &mut self.preference_error
            }
        };
        *slot = Some(message);
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_ui(&cc.egui_ctx);
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            screen: Screen::Login,
            ..Default::default()
        };
        let path = state_path();
        app.state_path = path.clone();
        match load_state(&path) {
            Ok(state) => app.restore_state(state),
            Err(error) => {
                app.set_status(Status::Error, format!("Could not read saved feed: {error}"))
            }
        }
        app.restore_sign_in(load_credentials(), discover_client);
        app.restore_preferences(&cc.egui_ctx);
        logging::debug(format!(
            "restored {} selected channel(s) and {} cached video(s)",
            app.selected_channels.len(),
            app.videos.len()
        ));
        app.load_profile(&cc.egui_ctx);
        if !app.selected_channels.is_empty() {
            app.load_feed(&cc.egui_ctx);
        }
        #[cfg(windows)]
        app.start_cookie_refresh(&cc.egui_ctx);
        app.last_input_at = Some(Instant::now());
        app.presence_main_since_ms = Some(chrono::Utc::now().timestamp_millis());
        app
    }

    fn busy(&self) -> bool {
        self.active_job.is_some()
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        for rx in [&self.event_rx, &self.profile_rx].into_iter().flatten() {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        let had_events = !events.is_empty();
        for event in events {
            match event {
                Event::LoggedIn(result) => {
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
                Event::Profile {
                    refresh_token,
                    result: Ok(profile),
                } if self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.refresh_token == refresh_token) =>
                {
                    self.profile = profile;
                    self.retain_images();
                    self.persist_cache();
                }
                Event::Profile { .. } => {}
                Event::Subscriptions(result) => {
                    self.active_job = None;
                    let refresh = std::mem::take(&mut self.pending_feed_refresh) || result.is_ok();
                    match result {
                        Ok(items) => {
                            self.subscriptions = items;
                            self.subscriptions_imported = true;
                            let previous = self.selected_channels.len();
                            self.selected_channels.retain(|id| {
                                self.subscriptions.iter().any(|item| &item.channel_id == id)
                            });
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
                Event::Feed { owner, result } => {
                    if !self.owns_feed(&owner) {
                        continue;
                    }
                    if self.active_job == Some(ActiveJob::Feed) {
                        self.active_job = None;
                    }
                    match result {
                        Ok((mut feed, selected))
                            if same_selection(&self.selected_channels, &selected) =>
                        {
                            if feed.successful_channels == 0 && !selected.is_empty() {
                                logging::warn("Couldn't refresh any selected channels; keeping the previous feed.");
                            } else {
                                merge_video_metadata(
                                    &mut feed.videos,
                                    self.videos
                                        .iter()
                                        .map(|video| VideoMetadata {
                                            video_id: video.video_id.clone(),
                                            duration: video.duration,
                                            view_count: video.view_count,
                                        })
                                        .collect(),
                                );
                                self.videos = feed.videos;
                                self.retain_images();
                                self.notice = None;
                                if feed.failed_channels > 0 {
                                    logging::warn(format!(
                                        "{} channel{} couldn't be refreshed.",
                                        feed.failed_channels,
                                        if feed.failed_channels == 1 { "" } else { "s" }
                                    ));
                                }
                                self.error = None;
                                self.persist_cache();
                            }
                        }
                        Ok(_) => self.load_feed(ctx),
                        Err(message) => self.set_status(Status::Error, message),
                    }
                }
                Event::Enriched {
                    owner,
                    selected,
                    videos,
                } if self.owns_feed(&owner)
                    && same_selection(&self.selected_channels, &selected) =>
                {
                    merge_video_metadata(&mut self.videos, videos);
                    self.persist_cache();
                }
                Event::Enriched { .. } => {}
                Event::LoggedOut(outcome) => {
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
            }
        }
        if had_events {
            ctx.request_repaint();
        }
    }

    fn settings_visible(&self) -> bool {
        self.settings_open || self.settings_visibility > 0.0
    }
}

impl eframe::App for FeedlessApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.presence = None;
        #[cfg(windows)]
        {
            self.flush_playback_progress();
            self.cookie_setup = None;
        }
        if let Some(state) = &mut self.playback {
            state.cancel.cancel();
            if let Some(result) = state.result.take() {
                drop(result.recv_timeout(Duration::from_secs(6)));
            }
            drop(state.media.take());
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.track_input(ctx);
        self.poll_events(ctx);
        #[cfg(windows)]
        self.poll_cookie_setup();
        #[cfg(windows)]
        self.poll_cookie_check();
        #[cfg(windows)]
        self.poll_cookie_refresh();
        self.poll_playback(ctx);
        self.images.poll(ctx);
        self.settings_animation(ctx);
        let refresh = ctx.input(|input| input.key_pressed(egui::Key::F5));
        if refresh && feed_shortcuts_enabled(self.screen, self.modal_visible()) {
            self.load_feed(ctx);
        }
        self.player_bounds = None;
        #[cfg(target_os = "windows")]
        if self.playing.is_some()
            && !self.popup_visible()
            && ctx.input(|input| input.modifiers.alt && input.key_pressed(egui::Key::Enter))
        {
            // the page handles this too when the webview has focus; whichever
            // side receives the key syncs the other to the same state.
            let fullscreen = !self.playback.as_ref().is_some_and(|state| state.fullscreen);
            if let Some(state) = &mut self.playback {
                state.fullscreen = fullscreen;
            }
            if let Some(player) = &self.player {
                let _ = player.set_fullscreen(fullscreen);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
        }
        let fullscreen = self.playback.as_ref().is_some_and(|state| state.fullscreen);
        // a modal over a fullscreen player still renders (page and popup);
        // the native child stays visible but paused and region-clipped around the popup for that pass.
        if fullscreen && !self.modal_visible() {
            self.player_bounds = Some(ctx.screen_rect());
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                if let Some(state) = &mut self.playback {
                    state.fullscreen = false;
                }
                #[cfg(target_os = "windows")]
                if let Some(player) = &self.player {
                    let _ = player.set_fullscreen(false);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        } else {
            self.header(ctx);
            self.central_panel(ctx);
            self.settings_popup(ctx);
            #[cfg(windows)]
            self.cookie_setup_popup(ctx);
        }
        #[cfg(target_os = "windows")]
        self.sync_player(ctx, _frame);
        self.sync_presence(ctx);
        #[cfg(windows)]
        if self.cookie_check.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if self.busy() || self.playback.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

/// F5 and feed shortcuts need the feed page and no modal (settings,
/// including its closing fade, or the Windows cookie popup).
fn feed_shortcuts_enabled(screen: Screen, modal_visible: bool) -> bool {
    screen == Screen::Feed && !modal_visible
}

fn input_has_activity(events: &[egui::Event]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            egui::Event::PointerMoved(_)
                | egui::Event::PointerButton { .. }
                | egui::Event::Key { .. }
                | egui::Event::MouseWheel { .. }
                | egui::Event::Touch { .. }
                | egui::Event::Text(_)
        )
    })
}

/// Spawns one background worker and wakes the UI when it finishes. Work
/// that publishes earlier results (feed RSS before enrichment) requests its
/// own repaint; cancellation stays with the caller's `CancelToken`/`Job`.
fn spawn_worker(ctx: &egui::Context, work: impl FnOnce() + Send + 'static) {
    let ctx = ctx.clone();
    thread::spawn(move || {
        work();
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests;
