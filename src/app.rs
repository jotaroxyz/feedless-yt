#[cfg(windows)]
use crate::playback::player;
use crate::{
    data::{
        model::{Profile, Subscription, Video, VideoMetadata, WatchProgress},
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
pub(crate) mod text;
mod ui;

pub const HEADER_HEIGHT: f32 = 64.0;

#[derive(Debug, Default)]
struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    fn new() -> Self {
        Self::default()
    }

    fn shared(&self) -> Arc<AtomicBool> {
        self.flag.clone()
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

#[derive(Debug)]
struct Job<T> {
    cancel: CancelToken,
    result: Option<Receiver<T>>,
}

impl<T> Job<T> {
    fn new(cancel: CancelToken, result: Receiver<T>) -> Self {
        Self {
            cancel,
            result: Some(result),
        }
    }

    fn take_reply(&mut self, disconnected: impl FnOnce() -> T) -> Option<T> {
        let reply = match self.result.as_ref()?.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Disconnected) => disconnected(),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        self.result = None;
        Some(reply)
    }

    #[cfg(windows)]
    fn finish(slot: &mut Option<Self>, disconnected: impl FnOnce() -> T) -> Option<(T, bool)> {
        let mut job = slot.take()?;
        let Some(reply) = job.take_reply(disconnected) else {
            *slot = Some(job);
            return None;
        };
        Some((reply, job.cancel.is_cancelled()))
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

#[derive(Default)]
struct Services {
    subscription_worker: Option<SubscriptionWorker>,
    login_worker: Option<LoginWorker>,
    #[cfg(windows)]
    cookie_checker: Option<CookieChecker>,
    #[cfg(windows)]
    cookie_refresher: Option<CookieRefresher>,
}

impl Services {
    fn production() -> Self {
        Self::default()
    }
}

#[derive(Default)]
struct PlaybackState {
    video: Option<Video>,
    job: Option<Job<Result<stream::Media, String>>>,
    media: Option<stream::Media>,
    subscriber_count: Option<u64>,
    fullscreen: bool,
    bounds: Option<egui::Rect>,
    #[cfg(windows)]
    player: Option<player::Player>,
    last_progress_save: Option<Instant>,
    progress_anchor: Option<crate::platform::presence::Anchor>,
    started_ms: i64,
}

impl PlaybackState {
    fn stop(&mut self) {
        self.progress_anchor = None;
        self.job = None;
        if let Some(media) = self.media.take() {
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

#[cfg(windows)]
#[derive(Default)]
struct CookieState {
    status: CookieStatus,
    check_error: Option<String>,
    popup_forced: bool,
    setup: Option<CookieSetup>,
    check: Option<CookieCheck>,
    refresh: Option<CookieRefresh>,
}

#[derive(Default)]
struct PresenceState {
    handle: Option<crate::platform::presence::Handle>,
    app_id: Option<String>,
    id_missing_logged: bool,
    discovery_at: Option<Instant>,
    last: Option<crate::platform::presence::Activity>,
    main_since_ms: Option<i64>,
    was_playing: bool,
    last_input_at: Option<Instant>,
}

#[derive(Default)]
pub struct FeedlessApp {
    ctx: egui::Context,
    client: Option<OAuthClient>,
    session: Option<Session>,
    profile: Profile,
    images: images::ImageCache,
    header_logo: Option<egui::TextureHandle>,
    watch_history_open: bool,
    playback: Option<PlaybackState>,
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
    #[cfg(windows)]
    profile_popup_rect: Option<egui::Rect>,
    settings_open: bool,
    settings_visibility: f32,
    services: Services,
    #[cfg(windows)]
    cookies: CookieState,
    presence: PresenceState,
    active_job: Option<ActiveJob>,
    pending_feed_refresh: bool,
    state_path: Option<PathBuf>,
    #[cfg(windows)]
    session_path: Option<PathBuf>,
    preferences: Preferences,
    cleanup_pending: bool,
    feed_cancel: Option<CancelToken>,
    metadata_gate: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Screen {
    #[default]
    Login,
    Feed,
}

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

#[derive(Clone, Copy)]
enum Status {
    Error,
    Notice,
    PreferenceError,
}

impl FeedlessApp {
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
            services: Services::production(),
            ..Default::default()
        };
        let path = state_path();
        app.state_path = path.clone();
        #[cfg(windows)]
        {
            app.session_path = crate::cookies::cache::session_path();
        }
        match load_state(&path) {
            Ok(state) => app.restore_state(state),
            Err(error) => app.set_status(
                Status::Error,
                format!("Could not read saved feed: {}", text::storage(&error)),
            ),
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
        app.presence.last_input_at = Some(Instant::now());
        app.presence.main_since_ms = Some(chrono::Utc::now().timestamp_millis());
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
                Event::LoggedIn(result) => self.handle_logged_in(result, ctx),
                Event::Profile {
                    refresh_token,
                    result,
                } => self.handle_profile(&refresh_token, result),
                Event::Subscriptions(result) => self.handle_subscriptions(result, ctx),
                Event::Feed { owner, result } => self.handle_feed(&owner, result, ctx),
                Event::Enriched {
                    owner,
                    selected,
                    videos,
                } => self.handle_enriched(&owner, &selected, videos),
                Event::LoggedOut(outcome) => self.handle_logged_out(outcome),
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
        self.presence.handle = None;
        #[cfg(windows)]
        {
            self.flush_playback_progress();
            self.cookies.setup = None;
        }
        if let Some(state) = &mut self.playback {
            if let Some(job) = state.job.take() {
                job.cancel.cancel();
                if let Some(receiver) = job.result {
                    drop(receiver.recv_timeout(Duration::from_secs(6)));
                }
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
        if let Some(state) = &mut self.playback {
            state.bounds = None;
        }
        #[cfg(windows)]
        if self.playing().is_some()
            && !self.popup_visible()
            && ctx.input(|input| input.modifiers.alt && input.key_pressed(egui::Key::Enter))
        {
            let fullscreen = !self.playback.as_ref().is_some_and(|state| state.fullscreen);
            self.set_fullscreen(fullscreen);
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
        }
        let fullscreen = self.playback.as_ref().is_some_and(|state| state.fullscreen);
        if fullscreen && !self.modal_visible() {
            if let Some(state) = &mut self.playback {
                state.bounds = Some(ctx.screen_rect());
            }
            if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.set_fullscreen(false);
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        } else {
            self.header(ctx);
            self.central_panel(ctx);
            self.settings_popup(ctx);
            #[cfg(windows)]
            self.cookie_setup_popup(ctx);
        }
        #[cfg(windows)]
        self.sync_player(ctx, _frame);
        self.sync_presence(ctx);
        #[cfg(windows)]
        if self.cookies.check.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if self.busy() || self.playback.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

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

fn spawn_worker(ctx: &egui::Context, work: impl FnOnce() + Send + 'static) {
    let ctx = ctx.clone();
    thread::spawn(move || {
        work();
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests;
