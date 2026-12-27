#[cfg(windows)]
use crate::playback::player;
use crate::{
    data::{
        model::{Profile, Subscription, Video, VideoMetadata},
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
    path::PathBuf,
    sync::{atomic::AtomicBool, mpsc::Sender, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

mod account;
#[cfg(windows)]
mod cookies;
mod feed;
mod format;
mod persistence;
mod playback;
mod popup;
mod presence;
pub(crate) mod text;
mod time_limit;
mod ui;
#[cfg(windows)]
mod updater;
mod work;
mod workspace;

pub(crate) use work::{ActiveJob, CancelToken, Job};

#[cfg(test)]
pub(super) use work::Work;
#[cfg(test)]
pub(super) use workspace::Workspace;

pub const HEADER_HEIGHT: f32 = 64.0;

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

#[derive(Default)]
struct Services {
    subscription_worker: Option<SubscriptionWorker>,
    login_worker: Option<LoginWorker>,
}

#[derive(Default)]
struct PlaybackState {
    video: Option<Video>,
    job: Option<Job<Result<stream::Media, playback::StreamFailure>>>,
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
        self.media = None;
    }
}

impl Drop for PlaybackState {
    fn drop(&mut self) {
        self.stop();
    }
}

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
type CookieCheck = Job<Result<(), crate::cookies::session::SnapshotError>>;

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionKind {
    Login,
    Connect,
    Refresh,
    Playback,
}

#[cfg(windows)]
impl SessionKind {
    fn is_visible(self) -> bool {
        matches!(self, Self::Login | Self::Connect)
    }
}

#[cfg(windows)]
struct SessionState {
    kind: SessionKind,
    url: String,
    view: Option<crate::cookies::session::View>,
    cookies_pending: bool,
    requested_at: Option<Instant>,
    error: Option<String>,
    store: Option<Job<Result<(), crate::cookies::session::SnapshotError>>>,
    pending_video: Option<Video>,
}

#[cfg(windows)]
impl SessionState {
    fn new(kind: SessionKind, url: impl Into<String>, pending_video: Option<Video>) -> Self {
        Self {
            kind,
            url: url.into(),
            view: None,
            cookies_pending: false,
            requested_at: None,
            error: None,
            store: None,
            pending_video,
        }
    }
}

#[cfg(windows)]
#[derive(Default)]
struct CookieState {
    status: CookieStatus,
    check_error: Option<String>,
    check: Option<CookieCheck>,
    session: Option<SessionState>,
    login: Option<CancelToken>,
}

enum PresenceAppId {
    Found(String),
    Missing,
    Error,
}

#[derive(Default)]
struct PresenceState {
    handle: Option<crate::platform::presence::Handle>,
    app_id: Option<String>,
    app_id_job: Option<Job<PresenceAppId>>,
    id_missing_logged: bool,
    discovery_at: Option<Instant>,
    last: Option<crate::platform::presence::Activity>,
    main_since_ms: Option<i64>,
    was_playing: bool,
    last_input_at: Option<Instant>,
}

#[derive(Default)]
pub struct FeedlessApp {
    workspace: workspace::Workspace,
    images: images::ImageCache,
    header_logo: Option<egui::TextureHandle>,
    playback: Option<PlaybackState>,
    page: Page,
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
    time_limit: time_limit::TimeLimitState,
    #[cfg(windows)]
    updater: updater::UpdatePhase,
    work: work::Work,
    state_path: Option<PathBuf>,
    #[cfg(windows)]
    session_path: Option<PathBuf>,
    preferences: Preferences,
    cleanup_pending: bool,
    persistence: persistence::Persistence,
    metadata_gate: Arc<Mutex<()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Login,
    Feed,
    History,
    Player,
}

impl Page {
    pub(super) fn is_login(self) -> bool {
        matches!(self, Self::Login)
    }

    pub(super) fn shows_back(self) -> bool {
        matches!(self, Self::History | Self::Player)
    }

    pub(super) fn keeps_feed_margin(self) -> bool {
        matches!(self, Self::Feed | Self::History | Self::Player)
    }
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
            Status::Error => &mut self.error,
            Status::Notice => &mut self.notice,
            Status::PreferenceError => &mut self.preference_error,
        };
        *slot = Some(message);
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_ui(&cc.egui_ctx);
        let mut app = Self {
            page: Page::Login,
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
            "app restored selected_channels={} cached_videos={}",
            app.workspace.selected_channels.len(),
            app.workspace.videos.len()
        ));
        app.load_profile(&cc.egui_ctx);
        if !app.workspace.selected_channels.is_empty() {
            app.load_feed(&cc.egui_ctx);
        }
        #[cfg(windows)]
        if app.preferences.cookies == crate::data::preferences::CookieSource::ConnectedBrowser
            && app.has_session_profile()
        {
            app.reload_cookie_status(&cc.egui_ctx);
        }
        app.presence.last_input_at = Some(Instant::now());
        app.presence.main_since_ms = Some(chrono::Utc::now().timestamp_millis());
        app.time_limit.started_at = Some(Instant::now());
        #[cfg(windows)]
        app.start_update_check(&cc.egui_ctx);
        app
    }

    fn busy(&self) -> bool {
        self.work.busy()
    }

    fn poll_persistence(&mut self) {
        while let Some(error) = self.persistence.error() {
            self.set_status(
                Status::Error,
                format!("Could not save app data: {}", text::storage(&error)),
            );
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        let events = self.work.drain();
        let had_events = !events.is_empty();
        for event in events {
            match event {
                Event::LoggedIn(result) if self.work.active == Some(ActiveJob::Login) => {
                    self.handle_logged_in(result, ctx);
                }
                Event::Subscriptions(result)
                    if self.work.active == Some(ActiveJob::Subscriptions) =>
                {
                    self.handle_subscriptions(result, ctx);
                }
                Event::LoggedOut(outcome) if self.work.active == Some(ActiveJob::Logout) => {
                    self.handle_logged_out(outcome);
                }
                Event::LoggedIn(_) | Event::Subscriptions(_) | Event::LoggedOut(_) => {}
                Event::Profile {
                    refresh_token,
                    result,
                } => self.handle_profile(&refresh_token, result),
                Event::Feed { owner, result } => self.handle_feed(&owner, result, ctx),
                Event::Enriched {
                    owner,
                    selected,
                    videos,
                } => self.handle_enriched(&owner, &selected, videos),
            }
        }
        if had_events {
            ctx.request_repaint();
        }
    }

    fn settings_visible(&self) -> bool {
        self.settings_open || self.settings_visibility > 0.0
    }

    fn refresh_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.key_pressed(egui::Key::F5))
            && feed_shortcuts_enabled(self.page, self.popup_visible())
        {
            self.load_feed(ctx);
        }
    }
}

impl eframe::App for FeedlessApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.presence.handle = None;
        #[cfg(windows)]
        {
            self.flush_playback_progress();
            self.cookies.session = None;
            self.cookies.login = None;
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
        self.persistence.quiesce();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.track_input(ctx);
        self.poll_persistence();
        self.poll_events(ctx);
        #[cfg(windows)]
        self.poll_cookie_check();
        #[cfg(windows)]
        self.poll_session(ctx);
        self.poll_playback(ctx);
        self.poll_time_limit(ctx);
        #[cfg(windows)]
        self.poll_updater(ctx);
        self.images.poll(ctx);
        self.settings_animation(ctx);
        #[cfg(windows)]
        self.activate_update_prompt(ctx);
        self.refresh_shortcut(ctx);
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
            self.session_popup(ctx);
            self.time_limit_popup(ctx);
            #[cfg(windows)]
            self.update_popup(ctx);
        }
        #[cfg(windows)]
        self.sync_player(ctx, _frame);
        #[cfg(windows)]
        self.sync_session(ctx, _frame);
        self.sync_presence(ctx);
        #[cfg(windows)]
        if self.cookies.check.is_some() || self.cookies.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if self.busy() || self.playback_work() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

fn feed_shortcuts_enabled(page: Page, popup_visible: bool) -> bool {
    !page.is_login() && !popup_visible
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
