#[cfg(target_os = "windows")]
use crate::player;
use crate::{
    auth::{login_flow, revoke_token, session_access, Credentials, OAuthClient, Session},
    images, logging,
    model::{
        merge_video_metadata, record_watch_progress, resume_position_seconds, same_selection,
        validate_video_id, video_thumbnail_url, LocalState, Profile, Subscription, Video,
        VideoMetadata, WatchProgress,
    },
    rss,
    storage::{
        clear_saved_feed, delete_credentials, discover_client, discover_discord_app_id,
        load_credentials, load_preferences, load_state, preferences_path, save_credentials,
        save_json, state_path, Preferences,
    },
    stream,
    theme::{apply_theme, configure_ui, Theme},
    youtube::{fetch_profile, fetch_subscriptions, fetch_video_metadata},
};
use anyhow::{anyhow, Result};
use eframe::egui;
use reqwest::blocking::Client;
use std::{
    borrow::Cow,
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

mod popup;
mod ui;

pub(crate) const HEADER_HEIGHT: f32 = 64.0;

#[derive(Debug)]
struct FeedOwnerHandle {
    cancellation: Arc<AtomicBool>,
}

impl FeedOwnerHandle {
    fn new() -> Self {
        Self {
            cancellation: Arc::new(AtomicBool::new(false)),
        }
    }

    fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancellation.clone()
    }
}

impl Drop for FeedOwnerHandle {
    fn drop(&mut self) {
        self.cancellation.store(true, Ordering::Relaxed);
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

#[cfg(test)]
type SubscriptionWorker = fn(OAuthClient, Session, Sender<Event>, egui::Context);

#[cfg(all(windows, test))]
type CookieChecker = fn(&AtomicBool) -> Result<Vec<u8>, crate::cookie_bridge::Failure>;

#[cfg(all(windows, test))]
type CookieRefresher = fn(&AtomicBool) -> Result<Option<Vec<u8>>, crate::cookie_bridge::Failure>;

struct PlaybackState {
    cancel: Arc<AtomicBool>,
    result: Option<Receiver<Result<stream::Media, String>>>,
    media: Option<stream::Media>,
    subscriber_count: Option<u64>,
    fullscreen: bool,
    last_progress_save: Option<Instant>,
    progress_anchor: Option<crate::presence::Anchor>,
    started_ms: i64,
}

impl PlaybackState {
    fn stop(&mut self) {
        self.progress_anchor = None;
        self.cancel.store(true, Ordering::Release);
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
struct CookieSetup {
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<String, String>>,
}

#[cfg(windows)]
impl Drop for CookieSetup {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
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
struct CookieCheck {
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<Vec<u8>, crate::cookie_bridge::Failure>>,
}

#[cfg(windows)]
impl Drop for CookieCheck {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[cfg(windows)]
struct CookieRefresh {
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<Option<Vec<u8>>, crate::cookie_bridge::Failure>>,
}

#[cfg(windows)]
impl Drop for CookieRefresh {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct FeedlessApp {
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
    #[cfg(test)]
    subscription_worker: Option<SubscriptionWorker>,
    #[cfg(all(windows, test))]
    cookie_checker: Option<CookieChecker>,
    #[cfg(all(windows, test))]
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
    #[cfg(test)]
    login_worker: Option<fn(OAuthClient, Sender<Event>)>,
    active_job: Option<ActiveJob>,
    pending_feed_refresh: bool,
    state_path: Option<PathBuf>,
    preferences: Preferences,
    presence: Option<crate::presence::Handle>,
    presence_app_id: Option<String>,
    presence_id_missing_logged: bool,
    presence_discovery_at: Option<Instant>,
    presence_last: Option<crate::presence::Activity>,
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

impl FeedlessApp {
    /// user-facing error that is also recorded in the session log.
    fn fail(&mut self, message: impl Into<String>) {
        let message = message.into();
        logging::error(&message);
        self.error = Some(message);
    }

    /// user-facing status that is also recorded in the session log.
    fn notify(&mut self, message: impl Into<String>) {
        let message = message.into();
        logging::info(&message);
        self.notice = Some(message);
    }

    fn preference_fail(&mut self, message: impl Into<String>) {
        let message = message.into();
        logging::error(&message);
        self.preference_error = Some(message);
    }

    pub(crate) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_ui(&cc.egui_ctx);
        let mut app = Self {
            screen: Screen::Login,
            ..Default::default()
        };
        let path = state_path();
        app.state_path = path.clone();
        match load_state(&path) {
            Ok(state) => app.restore_state(state),
            Err(error) => app.fail(format!("Could not read saved feed: {error}")),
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

    fn start_stream(&mut self, video: &Video, ctx: &egui::Context) {
        if let Err(error) = validate_video_id(&video.video_id) {
            self.fail(error.to_string());
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.flush_playback_progress();
            self.flush_playback_volume();
        }
        let Some(state) = &mut self.playback else {
            return;
        };
        #[cfg(target_os = "windows")]
        {
            self.player = None;
        }
        state.stop();
        state.cancel = Arc::new(AtomicBool::new(false));
        state.subscriber_count = None;
        state.fullscreen = false;
        state.last_progress_save = None;
        let now_ms = chrono::Utc::now().timestamp_millis();
        state.started_ms = now_ms;
        state.progress_anchor = Some(crate::presence::Anchor {
            report_ms: now_ms,
            position_secs: resume_position_seconds(&self.watch_progress, video),
            duration_secs: video.duration.unwrap_or(0),
            paused: false,
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        let start_seconds = resume_position_seconds(&self.watch_progress, video);
        logging::info(format!("opening video {}", video.video_id));
        self.playing = Some(video.clone());
        self.error = None;
        self.notice = None;
        let id = video.video_id.clone();
        let cookies = self.preferences.cookies.clone();
        let volume = self.preferences.volume_percent();
        let monitor = monitor_pixels(ctx);
        let palette = self.preferences.theme.palette();
        let background = (
            palette.background.r(),
            palette.background.g(),
            palette.background.b(),
        );
        let cancel = state.cancel.clone();
        let (tx, rx) = mpsc::channel();
        state.result = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = stream::resolve(
                &id,
                &cookies,
                start_seconds,
                background,
                stream::PlaybackOptions {
                    volume_percent: volume,
                    monitor,
                },
                cancel,
            )
            .map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    #[cfg(target_os = "windows")]
    fn flush_playback_progress(&mut self) {
        let Some((position, duration, playing)) = self
            .player
            .as_ref()
            .and_then(|player| player.take_progress())
        else {
            return;
        };
        let Some(video) = self.playing.clone() else {
            return;
        };
        if let Some(state) = &mut self.playback {
            state.progress_anchor = Some(crate::presence::Anchor {
                report_ms: chrono::Utc::now().timestamp_millis(),
                position_secs: position,
                duration_secs: duration,
                paused: !playing,
            });
        }
        if record_watch_progress(
            &mut self.watch_history,
            &mut self.watch_progress,
            video,
            position,
            duration,
        ) {
            if let Some(state) = &mut self.playback {
                state.last_progress_save = Some(Instant::now());
            }
            // autosave/error reporting: persist_cache surfaces save errors.
            self.persist_cache();
        }
    }

    #[cfg(target_os = "windows")]
    fn flush_playback_volume(&mut self) {
        let Some(volume) = self.player.as_ref().and_then(|player| player.take_volume()) else {
            return;
        };
        if self.preferences.volume != Some(volume) {
            self.preferences.volume = Some(volume);
            self.save_preferences();
        }
    }

    fn poll_playback(&mut self, ctx: &egui::Context) {
        if let Some(state) = &mut self.playback {
            let result = state.result.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Playback helper stopped. Retry playback.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
            if let Some(result) = result {
                state.result = None;
                match result {
                    Ok(media) => {
                        state.subscriber_count = media.subscriber_count;
                        if media.remembered_session {
                            logging::info("Using the remembered browser session.");
                        }
                        state.media = Some(media);
                    }
                    Err(error) => self.fail(error),
                }
            }
        }
        #[cfg(target_os = "windows")]
        if let Some(player) = &self.player {
            let refresh = player.take_refresh_request();
            let fullscreen = player.take_fullscreen_request();
            let progress = player.take_progress();
            let volume = player.take_volume();
            let error = player.take_error();
            if let Some(volume) = volume {
                if self.preferences.volume != Some(volume) {
                    self.preferences.volume = Some(volume);
                    self.save_preferences();
                }
            }
            if let Some((position, duration, playing)) = progress {
                // WebView2 input is invisible to egui; player progress
                // reports are the only sign of watching activity, so they
                // refresh the AFK clock on every report.
                self.last_input_at = Some(Instant::now());
                if let Some(state) = &mut self.playback {
                    state.progress_anchor = Some(crate::presence::Anchor {
                        report_ms: chrono::Utc::now().timestamp_millis(),
                        position_secs: position,
                        duration_secs: duration,
                        paused: !playing,
                    });
                }
                if let Some(video) = self.playing.clone() {
                    let due = self
                        .playback
                        .as_ref()
                        .and_then(|state| state.last_progress_save)
                        .is_none_or(|saved| saved.elapsed() >= Duration::from_secs(30));
                    if due
                        && record_watch_progress(
                            &mut self.watch_history,
                            &mut self.watch_progress,
                            video,
                            position,
                            duration,
                        )
                    {
                        if let Some(state) = &mut self.playback {
                            state.last_progress_save = Some(Instant::now());
                        }
                        self.persist_cache();
                    }
                }
            }
            if refresh {
                self.load_feed(ctx);
            }
            if let Some(fullscreen) = fullscreen {
                if let Some(state) = &mut self.playback {
                    state.fullscreen = fullscreen;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
            }
            if let Some(error) = error {
                self.flush_playback_progress();
                self.player = None;
                if let Some(state) = &mut self.playback {
                    state.stop();
                    state.fullscreen = false;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.fail(error);
            }
        }
    }

    fn restore_sign_in(
        &mut self,
        credentials: Result<Option<Credentials>>,
        discover_client: impl FnOnce() -> Result<Option<OAuthClient>>,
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
            Err(error) => self.fail(format!("Could not read saved sign-in: {error}")),
        }
        if self.client.is_none() {
            match discover_client() {
                Ok(client) => self.client = client,
                Err(error) => {
                    let message = match self.error.take() {
                        Some(previous) => format!("{previous}\n{error}"),
                        None => error.to_string(),
                    };
                    self.fail(message);
                }
            }
        }
    }

    fn restore_state(&mut self, state: LocalState) {
        self.selected_channels = state.selected_channels.into_iter().collect();
        self.subscriptions_imported = state.subscriptions.is_some();
        self.subscriptions = state.subscriptions.unwrap_or_default();
        self.profile = state.profile.unwrap_or_default();
        self.videos = state.videos;
        self.watch_history = state.watch_history;
        self.watch_progress = state.watch_progress;
        // drop progress whose video fell out of the capped history.
        self.watch_progress
            .retain(|video_id, _| self.watch_history.iter().any(|v| &v.video_id == video_id));
        if self.subscriptions_imported
            || !self.selected_channels.is_empty()
            || !self.videos.is_empty()
        {
            self.screen = Screen::Feed;
        }
    }

    fn local_state(&self) -> LocalState {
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

    fn persist_cache(&mut self) {
        let saved = self
            .state_path
            .as_ref()
            .map(|path| save_json(path, &self.local_state()));
        if let Some(Err(error)) = saved {
            self.fail(format!("Could not save app data: {error}"));
        }
    }

    fn restore_preferences(&mut self, ctx: &egui::Context) {
        match load_preferences(&self.state_path) {
            Ok(preferences) => {
                self.preferences = preferences;
                self.preference_error = None;
            }
            Err(error) => {
                self.preferences = Preferences::default();
                self.preference_fail(format!("Could not read theme preferences: {error}"));
            }
        }
        apply_theme(ctx, self.preferences.theme);
    }

    fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.preferences.theme = theme;
        apply_theme(ctx, theme);
        self.save_preferences();
        ctx.request_repaint();
    }

    pub(crate) fn set_discord_presence(&mut self, enabled: bool) {
        self.preferences.discord_presence = enabled;
        if enabled {
            // elapsed starts at enable-time, not pre-enable/login time.
            self.presence_main_since_ms = Some(chrono::Utc::now().timestamp_millis());
            self.presence_was_playing = self.playing.is_some();
        } else {
            self.presence = None;
            self.presence_last = None;
            self.presence_last_at = None;
            self.presence_id_missing_logged = false;
            self.presence_discovery_at = None;
        }
        self.save_preferences();
    }

    fn track_input(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input_has_activity(&input.events)) {
            self.last_input_at = Some(Instant::now());
        }
    }

    fn sync_presence(&mut self, ctx: &egui::Context) {
        if !self.preferences.discord_presence {
            self.presence = None;
            self.presence_last = None;
            self.presence_last_at = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
        let now_ms = chrono::Utc::now().timestamp_millis();
        let playing_now = self.playing.is_some();
        if self.presence_was_playing && !playing_now {
            self.presence_main_since_ms = Some(now_ms);
        }
        self.presence_was_playing = playing_now;
        if self.presence_main_since_ms.is_none() {
            self.presence_main_since_ms = Some(now_ms);
        }
        if !playing_now && self.screen != Screen::Feed {
            if self.presence_last.is_some() {
                if let Some(handle) = &self.presence {
                    handle.set(None);
                }
                self.presence_last = None;
                self.presence_last_at = None;
            }
            return;
        }
        if self.presence_app_id.is_none() {
            // discovery runs once per enable (toggle-on); retrying file IO
            // on the UI thread every 30s is not worth it. the
            // presence_discovery_at stamp records the attempt.
            if self.presence_discovery_at.is_some() {
                return;
            }
            self.presence_discovery_at = Some(Instant::now());
            match discover_discord_app_id() {
                Ok(Some(id)) => {
                    self.presence_app_id = Some(id);
                    self.presence_id_missing_logged = false;
                }
                Ok(None) => {
                    if !self.presence_id_missing_logged {
                        logging::debug("Discord presence: discord_app_id.json not found");
                        self.presence_id_missing_logged = true;
                    }
                    return;
                }
                Err(_) => {
                    if !self.presence_id_missing_logged {
                        logging::warn(
                            "Discord presence: could not read Discord app id configuration",
                        );
                        self.presence_id_missing_logged = true;
                    }
                    return;
                }
            }
        }
        if self.presence.is_none() {
            self.presence = Some(crate::presence::Handle::new(
                self.presence_app_id.clone().unwrap_or_default(),
            ));
        }
        let anchor = self
            .playback
            .as_ref()
            .and_then(|state| state.progress_anchor);
        let opened_ms = self
            .playback
            .as_ref()
            .map(|state| state.started_ms)
            .filter(|started| *started != 0)
            .unwrap_or(now_ms);
        let video = self
            .playing
            .as_ref()
            .map(|video| crate::presence::VideoSnap {
                title: video.title.clone(),
                channel: video.channel_title.clone(),
                video_id: video.video_id.clone(),
                thumbnail_url: video_thumbnail_url(video).map(|url| url.into_owned()),
                anchor,
                opened_ms,
                duration_secs: video.duration,
            });
        let activity = crate::presence::build_activity(&crate::presence::Snapshot {
            dark: self.preferences.theme.palette().dark,
            client_id: self.presence_app_id.clone().unwrap_or_default(),
            now_ms,
            video: video.clone(),
            settings_visible: self.settings_visible(),
            sleeping: crate::presence::is_sleeping(self.last_input_at, Instant::now()),
            main_since_ms: self.presence_main_since_ms.unwrap_or(now_ms),
        });
        // paused video: re-sending identical text only re-anchors the bar;
        // throttle those to one resend per 5 s.
        let paused = video
            .as_ref()
            .and_then(|video| video.anchor)
            .is_some_and(|anchor| anchor.paused);
        if let (Some(last), Some(sent_at)) = (&self.presence_last, self.presence_last_at) {
            let mut current = activity.clone();
            let mut previous = last.clone();
            current.timestamps = None;
            previous.timestamps = None;
            if paused && current == previous && sent_at.elapsed() < Duration::from_secs(5) {
                return;
            }
            if *last == activity {
                return;
            }
        }
        if let Some(handle) = &self.presence {
            handle.set(Some(activity.clone()));
        }
        self.presence_last = Some(activity);
        self.presence_last_at = Some(Instant::now());
    }

    fn save_preferences(&mut self) {
        let saved = preferences_path(&self.state_path)
            .ok_or_else(|| anyhow!("app data directory is unavailable"))
            .and_then(|path| save_json(&path, &self.preferences));
        match saved {
            Ok(()) => self.preference_error = None,
            Err(error) => self.preference_fail(format!("Could not save preferences: {error}")),
        }
    }

    #[cfg(windows)]
    fn connect_browser(&mut self, ctx: &egui::Context) {
        if self.cookie_setup.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, result) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result =
                crate::cookie_bridge::install_and_open(&flag).map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.cookie_setup = Some(CookieSetup { cancel, result });
    }

    #[cfg(windows)]
    fn poll_cookie_setup(&mut self) {
        let result = self
            .cookie_setup
            .as_ref()
            .and_then(|setup| match setup.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(
                    "Browser connector setup stopped; use Connect browser to retry".into(),
                )),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            let cancelled = self
                .cookie_setup
                .as_ref()
                .is_some_and(|setup| setup.cancel.load(Ordering::Acquire));
            self.cookie_setup = None;
            if cancelled {
                return;
            }
            match result {
                Ok(status) => {
                    self.preferences.cookies = stream::CookieSource::ConnectedBrowser;
                    self.save_preferences();
                    self.notify(status);
                    // the extension still has to be loaded by hand; probe again.
                    self.cookie_status = CookieStatus::Unknown;
                    self.cookie_check_error = None;
                }
                Err(error) => self.fail(error),
            }
        }
    }

    #[cfg(windows)]
    fn cookie_popup_open(&self) -> bool {
        self.cookie_popup_forced || !self.preferences.cookie_setup_completed
    }

    #[cfg(windows)]
    fn complete_cookie_setup(&mut self) {
        self.cookie_popup_forced = false;
        self.preferences.cookie_setup_completed = true;
        self.preferences.cookies = stream::CookieSource::ConnectedBrowser;
        self.save_preferences();
    }

    /// Reload (Settings refresh icon / popup Check): a valid saved
    /// session is itself a connection, so validate the cache first and
    /// only probe the live connector on a miss.
    #[cfg(windows)]
    fn reload_cookie_status(&mut self, ctx: &egui::Context) {
        if self.cookie_check.is_some() {
            return;
        }
        if crate::cookie_cache::has_valid(&AtomicBool::new(false)) {
            self.cookie_status = CookieStatus::SavedSession;
            self.cookie_check_error = None;
            return;
        }
        self.start_cookie_check(ctx);
    }

    #[cfg(windows)]
    fn start_cookie_check(&mut self, ctx: &egui::Context) {
        if self.cookie_check.is_some() {
            return;
        }
        #[cfg(test)]
        let checker = self.cookie_checker;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, result) = mpsc::channel();
        let ctx = ctx.clone();
        self.cookie_status = CookieStatus::Checking;
        self.cookie_check_error = None;
        thread::spawn(move || {
            #[cfg(test)]
            let result = match checker {
                Some(checker) => checker(&flag),
                None => crate::cookie_bridge::snapshot_result(&flag),
            };
            #[cfg(not(test))]
            let result = crate::cookie_bridge::snapshot_result(&flag);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.cookie_check = Some(CookieCheck { cancel, result });
    }

    /// One-time refresh at startup: only when the default browser is
    /// already running do we ask the connector for a fresh snapshot and
    /// replace the remembered session. Never launches the browser and
    /// never touches the status indicator.
    #[cfg(windows)]
    fn start_cookie_refresh(&mut self, ctx: &egui::Context) {
        if self.cookie_refresh.is_some() || self.cookie_check.is_some() {
            return;
        }
        #[cfg(test)]
        let refresher = self.cookie_refresher;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, result) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            #[cfg(test)]
            let result = match refresher {
                Some(refresher) => refresher(&flag),
                None => default_cookie_snapshot(&flag),
            };
            #[cfg(not(test))]
            let result = default_cookie_snapshot(&flag);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.cookie_refresh = Some(CookieRefresh { cancel, result });
    }

    #[cfg(windows)]
    fn poll_cookie_refresh(&mut self) {
        let Some(check) = self.cookie_refresh.take() else {
            return;
        };
        let cancelled = check.cancel.load(Ordering::Acquire);
        match check.result.try_recv() {
            Ok(Ok(Some(bytes))) if !cancelled => {
                if crate::cookie_cache::store(&bytes, &AtomicBool::new(false)).is_ok() {
                    logging::debug("refreshed the remembered browser session at startup");
                }
            }
            Ok(_) => {}
            Err(mpsc::TryRecvError::Empty) => {
                self.cookie_refresh = Some(check);
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }

    #[cfg(windows)]
    fn poll_cookie_check(&mut self) {
        let result = self
            .cookie_check
            .as_ref()
            .and_then(|check| match check.result.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(crate::cookie_bridge::Failure::Disconnected))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            let cancelled = self
                .cookie_check
                .as_ref()
                .is_some_and(|check| check.cancel.load(Ordering::Acquire));
            self.cookie_check = None;
            if cancelled {
                self.cookie_status = CookieStatus::Unknown;
                return;
            }
            match result {
                Ok(bytes) => {
                    self.cookie_status = CookieStatus::Connected;
                    self.cookie_check_error = None;
                    // the successful probe is the one-time setup extract:
                    // remember it so playback no longer needs the browser.
                    if crate::cookie_cache::store(&bytes, &AtomicBool::new(false)).is_ok() {
                        logging::debug("remembered the browser session from setup");
                    }
                }
                Err(failure) => {
                    if crate::cookie_cache::has_valid(&AtomicBool::new(false)) {
                        self.cookie_status = CookieStatus::SavedSession;
                        self.cookie_check_error = None;
                    } else {
                        self.cookie_status = CookieStatus::NotConnected;
                        self.cookie_check_error = Some(failure.message().to_owned());
                    }
                }
            }
        }
    }

    fn owns_feed(&self, owner: &Arc<AtomicBool>) -> bool {
        self.feed_owner
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(&current.cancellation, owner))
            && !owner.load(Ordering::Relaxed)
    }

    fn busy(&self) -> bool {
        self.active_job.is_some()
    }

    fn reset_account(&mut self) {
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

    fn cancel_feed(&mut self) {
        self.feed_owner = None;
        if self.active_job == Some(ActiveJob::Feed) {
            self.active_job = None;
        }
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
                            self.fail(message);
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
                        Err(message) => self.fail(message),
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
                        Err(message) => self.fail(message),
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
                        Some(message) => self.fail(message),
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

    fn login(&mut self) {
        let Some(client) = self.client.clone() else {
            self.fail("OAuth client configuration is unavailable.");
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
        self.notify("Opening Google sign-in in your browser…");
        #[cfg(test)]
        let spawn_login = self.login_worker.unwrap_or(spawn_login);
        spawn_login(client, tx);
    }

    fn load_profile(&mut self, ctx: &egui::Context) {
        let (Some(client), Some(session)) = (self.client.clone(), self.session.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.profile_rx = Some(rx);
        spawn_profile(client, session, tx, ctx.clone());
    }

    fn load_subscriptions_with_access(&mut self, access_token: String, ctx: &egui::Context) {
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Subscriptions);
        spawn_subscriptions_with_access(access_token, tx, ctx.clone());
    }

    fn load_subscriptions(&mut self, ctx: &egui::Context) {
        let Some(session) = self.session.clone() else {
            self.fail("Sign in to refresh your subscriptions.");
            return;
        };
        if self.busy() {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.fail("OAuth client is unavailable. Please sign in again.");
            return;
        };
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Subscriptions);
        #[cfg(test)]
        let spawn_subscriptions = self.subscription_worker.unwrap_or(spawn_subscriptions);
        spawn_subscriptions(client, session, tx, ctx.clone());
    }

    fn load_feed(&mut self, ctx: &egui::Context) {
        if self.active_job == Some(ActiveJob::Subscriptions) {
            self.pending_feed_refresh = true;
            return;
        }
        if self.busy() {
            return;
        }
        let mut selected: Vec<String> = self.selected_channels.iter().cloned().collect();
        selected.sort();
        if selected.is_empty() {
            self.cancel_feed();
            self.videos.clear();
            self.retain_images();
            self.persist_cache();
            self.notify("Choose channels in Settings to build your feed.");
            return;
        }
        self.cancel_feed();
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.feed_owner = Some(owner);
        self.active_job = Some(ActiveJob::Feed);
        logging::debug(format!(
            "refreshing the feed for {} channel(s)",
            selected.len()
        ));
        spawn_feed(
            self.client.clone(),
            self.session.clone(),
            selected,
            cancellation,
            self.metadata_gate.clone(),
            tx,
            ctx.clone(),
        );
    }

    fn save_selection(&mut self) {
        self.persist_cache();
    }

    fn move_settings_channel(&mut self, channel_id: String, selected: bool) {
        if selected {
            self.selected_channels.remove(&channel_id);
        } else {
            self.selected_channels.insert(channel_id);
        }
        self.cancel_feed();
        self.pending_feed_refresh |= self.active_job == Some(ActiveJob::Subscriptions);
        self.videos.clear();
        self.retain_images();
        self.save_selection();
    }

    fn close_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        self.save_selection();
        self.pending_feed_refresh |= self.active_job == Some(ActiveJob::Login);
        self.load_feed(ctx);
    }

    fn logout(&mut self) {
        if self.busy() {
            return;
        }
        let refresh = self
            .session
            .as_ref()
            .map(|session| session.refresh_token.clone());
        self.start_logout(refresh);
    }

    fn start_logout(&mut self, refresh: Option<String>) {
        self.cancel_feed();
        self.close_player();
        self.profile_open = false;
        self.reset_account();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Logout);
        self.error = None;
        self.notify("Signing out and clearing local data…");
        spawn_logout(refresh, self.state_path.clone().unwrap_or_default(), tx);
    }

    fn retain_images(&mut self) {
        self.images.retain(
            self.videos
                .iter()
                .chain(self.watch_history.iter())
                .filter_map(video_thumbnail_url)
                .map(Cow::into_owned)
                .chain(
                    self.subscriptions
                        .iter()
                        .filter_map(|channel| channel.thumbnail_url.clone()),
                )
                .chain(self.profile.photo_url.clone()),
        );
    }

    fn close_player(&mut self) {
        #[cfg(target_os = "windows")]
        {
            self.flush_playback_progress();
            self.player = None;
        }
        self.playback = None;
        self.playing = None;
        self.player_bounds = None;
        // returning to the feed counts as activity, not instant AFK.
        self.last_input_at = Some(Instant::now());
    }

    fn open_settings(&mut self, ctx: &egui::Context) {
        if self.settings_open || self.active_job == Some(ActiveJob::Logout) {
            return;
        }
        // overlay over the current page: playback (even fullscreen) stays
        // up behind the popup, paused; `sync_player` pauses the media and
        // region-clips the popup rect out of the native child.
        self.profile_open = false;
        self.settings_open = true;
        if self.client.is_none()
            || matches!(
                self.active_job,
                Some(ActiveJob::Login | ActiveJob::Subscriptions)
            )
        {
            return;
        }
        let refresh = self.active_job == Some(ActiveJob::Feed);
        self.cancel_feed();
        if self.session.is_some() {
            self.load_subscriptions(ctx);
        } else {
            self.login();
        }
        self.pending_feed_refresh |= refresh;
    }

    fn settings_visible(&self) -> bool {
        self.settings_open || self.settings_visibility > 0.0
    }

    fn open_video(&mut self, video: &Video, ctx: &egui::Context) {
        if let Err(error) = validate_video_id(&video.video_id) {
            self.fail(error.to_string());
            return;
        }
        #[cfg(target_os = "windows")]
        {
            if self.playback.is_none() {
                self.playback = Some(PlaybackState {
                    cancel: Arc::new(AtomicBool::new(false)),
                    result: None,
                    media: None,
                    subscriber_count: None,
                    fullscreen: false,
                    last_progress_save: None,
                    progress_anchor: None,
                    started_ms: 0,
                });
            }
            self.start_stream(video, ctx);
        }
        #[cfg(not(target_os = "windows"))]
        {
            if self.playback.is_some() {
                self.start_stream(video, ctx);
            } else if let Err(error) = webbrowser::open(&format!(
                "https://www.youtube.com/watch?v={}",
                video.video_id
            )) {
                self.fail(format!("Could not open video: {error}"));
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn sync_player(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(media) = self
            .playback
            .as_ref()
            .and_then(|state| state.media.as_ref())
        else {
            self.player = None;
            return;
        };
        let Some(bounds) = self.player_bounds else {
            return;
        };
        // the native child is not clipped by egui paint, so region-clip it
        // to the area below the header (the whole screen while fullscreen)
        // minus any popup rect; the window stays visible (hiding a WebView
        // interrupts playback) and the media pauses only while a modal
        // popup is up — the profile menu leaves it playing.
        let screen = ctx.screen_rect();
        let clip = if self.playback.as_ref().is_some_and(|state| state.fullscreen) {
            screen
        } else {
            egui::Rect::from_min_max(
                egui::pos2(screen.min.x, screen.min.y + HEADER_HEIGHT),
                screen.max,
            )
        };
        let modal_paused = self.modal_visible();
        let excluded = self.popup_occlusion_rect(ctx);
        let result = if let Some(player) = &mut self.player {
            let result = player.set_bounds(bounds, clip, ctx.zoom_factor(), excluded);
            if result.is_ok() {
                let _ = player.set_popup_paused(modal_paused);
            }
            result
        } else {
            player::Player::new(
                frame,
                ctx,
                &media.page_url,
                bounds,
                clip,
                &self.preferences.theme.palette(),
            )
            .map(|mut player| {
                let _ = player.set_popup_paused(modal_paused);
                self.player = Some(player);
            })
        };
        if let Err(error) = result {
            self.player = None;
            if let Some(state) = &mut self.playback {
                state.stop();
            }
            self.fail(format!("Could not open the in-app player: {error}"));
        }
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
            state.cancel.store(true, Ordering::Release);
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
        if refresh
            && !self.modal_visible()
            && feed_shortcuts_enabled(self.screen, self.settings_visible())
        {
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

#[cfg(windows)]
fn default_cookie_snapshot(
    cancel: &AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookie_bridge::Failure> {
    if !crate::cookie_bridge::default_browser_running(cancel) {
        return Ok(None);
    }
    crate::cookie_bridge::snapshot_result(cancel).map(Some)
}

fn feed_shortcuts_enabled(screen: Screen, settings_visible: bool) -> bool {
    screen == Screen::Feed && !settings_visible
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

fn spawn_login(client: OAuthClient, tx: Sender<Event>) {
    thread::spawn(move || {
        let result = login_flow(&client).and_then(|(session, access_token)| {
            save_credentials(&Credentials {
                client,
                refresh_token: session.refresh_token.clone(),
            })?;
            Ok((session, access_token))
        });
        let _ = tx.send(Event::LoggedIn(result.map_err(|error| error.to_string())));
    });
}

fn spawn_profile(
    client_config: OAuthClient,
    session: Session,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let result = feed_http_client()
            .and_then(|client| {
                let access = session_access(&client, &client_config, &session)?;
                fetch_profile(&client, &access)
            })
            .map_err(|error| error.to_string());
        let _ = tx.send(Event::Profile {
            refresh_token: session.refresh_token,
            result,
        });
        ctx.request_repaint();
    });
}

fn spawn_subscriptions_with_access(access_token: String, tx: Sender<Event>, ctx: egui::Context) {
    thread::spawn(move || {
        let result =
            feed_http_client().and_then(|client| fetch_subscriptions(&client, &access_token));
        let _ = tx.send(Event::Subscriptions(
            result.map_err(|error| error.to_string()),
        ));
        ctx.request_repaint();
    });
}

fn spawn_subscriptions(
    client_config: OAuthClient,
    session: Session,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let result = feed_http_client().and_then(|client| {
            let access = session_access(&client, &client_config, &session)?;
            fetch_subscriptions(&client, &access)
        });
        let _ = tx.send(Event::Subscriptions(
            result.map_err(|error| error.to_string()),
        ));
        ctx.request_repaint();
    });
}

fn spawn_feed(
    client_config: Option<OAuthClient>,
    session: Option<Session>,
    selected: Vec<String>,
    cancellation: Arc<AtomicBool>,
    metadata_gate: Arc<Mutex<()>>,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let requested = selected.clone();
        let client = rss::feed_client();
        let result = client
            .as_ref()
            .map(|client| rss::fetch_feed(client, &selected, &cancellation))
            .map_err(|error| error.to_string());
        let feed = result.as_ref().ok().cloned();
        if tx
            .send(Event::Feed {
                owner: cancellation.clone(),
                result: result.map(|feed| (feed, requested.clone())),
            })
            .is_err()
        {
            return;
        }
        ctx.request_repaint();

        let (Ok(client), Some(feed), Some(config), Some(session)) = (
            client,
            feed.filter(|feed| feed.successful_channels > 0 && !feed.videos.is_empty()),
            client_config,
            session,
        ) else {
            return;
        };
        let metadata = run_metadata_operation(
            &feed.videos,
            &cancellation,
            &metadata_gate,
            || session_access(&client, &config, &session),
            |access, videos, cancelled| fetch_video_metadata(&client, access, videos, cancelled),
        );
        if let Ok(videos) = metadata {
            if cancellation.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(Event::Enriched {
                owner: cancellation,
                selected: requested,
                videos,
            });
            ctx.request_repaint();
        }
    });
}

fn run_metadata_operation(
    videos: &[Video],
    cancelled: &AtomicBool,
    gate: &Mutex<()>,
    access: impl FnOnce() -> Result<String>,
    fetch: impl FnOnce(&str, &[Video], &AtomicBool) -> Result<Vec<VideoMetadata>>,
) -> Result<Vec<VideoMetadata>> {
    if videos.is_empty() {
        return Ok(Vec::new());
    }
    let _guard = gate
        .lock()
        .map_err(|_| anyhow!("metadata operation gate unavailable"))?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(anyhow!("metadata operation cancelled"));
    }
    let access = access()?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(anyhow!("metadata operation cancelled"));
    }
    let metadata = fetch(&access, videos, cancelled)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(anyhow!("metadata operation cancelled"));
    }
    Ok(metadata)
}

fn feed_http_client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .build()?)
}

fn run_logout(
    refresh_token: Option<&str>,
    revoke: impl FnOnce(&str) -> Result<()>,
    clear_cache: impl FnOnce() -> Result<()>,
    clear_credentials: impl FnOnce() -> Result<()>,
) -> LogoutOutcome {
    let remote_error = refresh_token.and_then(|token| {
        revoke(token)
            .err()
            .map(|error| format!("Google revocation failed: {error}"))
    });
    let cache_error = clear_cache()
        .err()
        .map(|error| format!("Could not clear local app data: {error}"));
    let credential_error = clear_credentials()
        .err()
        .map(|error| format!("Could not clear saved sign-in: {error}"));
    LogoutOutcome {
        remote_error,
        cache_error,
        credential_error,
    }
}

fn spawn_logout(refresh_token: Option<String>, state_path: PathBuf, tx: Sender<Event>) {
    thread::spawn(move || {
        let outcome = run_logout(
            refresh_token.as_deref(),
            revoke_token,
            || Ok(clear_saved_feed(&state_path)?),
            delete_credentials,
        );
        let _ = tx.send(Event::LoggedOut(outcome));
    });
}

#[cfg(test)]
mod tests {
    use super::{
        feed_shortcuts_enabled, input_has_activity, run_logout, run_metadata_operation, spawn_feed,
        ActiveJob, Event, FeedOwnerHandle, FeedlessApp, LogoutOutcome, PlaybackState, Screen,
    };
    use crate::auth::{Credentials, OAuthClient, Session};
    use crate::model::{
        merge_video_metadata, same_selection, validate_video_id, LocalState, Profile, Subscription,
        Video, VideoMetadata,
    };
    use crate::rss;
    use crate::storage::{
        clear_saved_feed, load_preferences, load_state, preferences_path, Preferences,
    };
    use crate::theme::Theme;
    use crate::youtube::fetch_subscriptions_with;
    use anyhow::anyhow;
    use chrono::{DateTime, Utc};
    use eframe::egui::{self, Color32};
    use std::{
        collections::HashSet, fs, path::PathBuf, sync::atomic::AtomicBool, sync::atomic::Ordering,
        sync::mpsc, sync::Arc, sync::Mutex, thread, time::Duration,
    };

    fn synthetic_path(name: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "feedless-yt-{name}-{}-{timestamp}.json",
            std::process::id()
        ))
    }

    fn synthetic_video(title: &str) -> Video {
        Video {
            video_id: "Abc_-012345".into(),
            channel_id: "channel-a".into(),
            title: title.into(),
            channel_title: "Example channel".into(),
            published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        }
    }

    fn settings_app(count: usize) -> FeedlessApp {
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            subscriptions: (0..count)
                .map(|index| Subscription {
                    channel_id: format!("channel-{index}"),
                    title: format!("Channel {index}"),
                    description: "description must not be drawn".into(),
                    thumbnail_url: None,
                })
                .collect(),
            selected_channels: (0..count)
                .filter(|index| index % 2 == 0)
                .map(|index| format!("channel-{index}"))
                .collect(),
            ..Default::default()
        };
        app.open_settings(&egui::Context::default());
        app
    }

    fn synthetic_subscription_failure(
        _: OAuthClient,
        _: Session,
        tx: mpsc::Sender<Event>,
        _: egui::Context,
    ) {
        tx.send(Event::Subscriptions(Err("synthetic import failure".into())))
            .unwrap();
    }

    fn synthetic_login_failure(_: OAuthClient, tx: mpsc::Sender<Event>) {
        tx.send(Event::LoggedIn(Err("synthetic login failure".into())))
            .unwrap();
    }

    #[test]
    fn opening_settings_refreshes_once_per_open_and_resumes_interrupted_feed_on_failure() {
        let ctx = egui::Context::default();
        for signed_in in [false, true] {
            for refreshing in [false, true] {
                let mut app = FeedlessApp {
                    client: Some(OAuthClient {
                        client_id: "synthetic-client".into(),
                        client_secret: "synthetic-secret".into(),
                    }),
                    session: signed_in.then(|| Session::new("synthetic-session".into())),
                    selected_channels: HashSet::from(["invalid/channel".into()]),
                    videos: vec![synthetic_video("cached")],
                    active_job: refreshing.then_some(ActiveJob::Feed),
                    feed_owner: refreshing.then(FeedOwnerHandle::new),
                    subscription_worker: Some(synthetic_subscription_failure),
                    login_worker: Some(synthetic_login_failure),
                    ..Default::default()
                };
                let cancelled = app.feed_owner.as_ref().map(FeedOwnerHandle::cancellation);
                let import = Some(if signed_in {
                    ActiveJob::Subscriptions
                } else {
                    ActiveJob::Login
                });
                app.open_settings(&ctx);
                app.open_settings(&ctx);
                assert!(app.settings_open);
                assert_eq!(app.active_job, import);
                assert_eq!(app.pending_feed_refresh, refreshing);
                assert_eq!(app.videos[0].title, "cached");
                if let Some(cancelled) = cancelled {
                    assert!(cancelled.load(Ordering::Relaxed));
                }
                app.poll_events(&ctx);
                let job = refreshing.then_some(ActiveJob::Feed);
                assert_eq!(app.active_job, job);
                assert!(!app.pending_feed_refresh);
                assert!(app.error.as_deref().unwrap().contains("synthetic"));
                assert_eq!(app.videos[0].title, "cached");
                app.open_settings(&ctx);
                assert_eq!(app.active_job, job);
                app.close_settings(&ctx);
                let owner = app.feed_owner.as_ref().unwrap().cancellation();
                app.close_settings(&ctx);
                assert!(app.owns_feed(&owner));
                app.open_settings(&ctx);
                assert_eq!(app.active_job, import);
                assert!(app.pending_feed_refresh);
                assert!(owner.load(Ordering::Relaxed));
            }
        }
    }

    #[test]
    fn opening_settings_preserves_login_import_and_logout_receivers() {
        let ctx = egui::Context::default();
        for job in [
            ActiveJob::Login,
            ActiveJob::Subscriptions,
            ActiveJob::Logout,
        ] {
            let (tx, rx) = mpsc::channel();
            let mut app = FeedlessApp {
                client: Some(OAuthClient {
                    client_id: "synthetic-client".into(),
                    client_secret: "synthetic-secret".into(),
                }),
                session: Some(Session::new("synthetic-session".into())),
                active_job: Some(job),
                event_rx: Some(rx),
                pending_feed_refresh: true,
                profile_open: true,
                playing: Some(synthetic_video("playing")),
                subscription_worker: Some(synthetic_subscription_failure),
                login_worker: Some(synthetic_login_failure),
                ..Default::default()
            };
            app.open_settings(&ctx);
            app.open_settings(&ctx);
            assert_eq!(app.settings_open, job != ActiveJob::Logout);
            assert_eq!(app.profile_open, job == ActiveJob::Logout);
            assert!(
                app.playing.is_some(),
                "settings overlays, never closes, playback"
            );
            assert_eq!(app.active_job, Some(job));
            assert!(app.pending_feed_refresh);
            tx.send(Event::Subscriptions(Err("original receiver".into())))
                .expect("opening settings must preserve active work");
            assert!(matches!(
                app.event_rx.as_ref().unwrap().try_recv().unwrap(),
                Event::Subscriptions(Err(message)) if message == "original receiver"
            ));
            assert!(app.event_rx.as_ref().unwrap().try_recv().is_err());
        }
    }

    #[test]
    fn closing_settings_during_login_retains_refresh_through_login_failure() {
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            settings_open: true,
            active_job: Some(ActiveJob::Login),
            event_rx: Some(rx),
            selected_channels: HashSet::from(["invalid/channel".into()]),
            ..Default::default()
        };
        app.close_settings(&ctx);
        assert!(!app.settings_open);
        assert!(app.pending_feed_refresh);
        assert_eq!(app.active_job, Some(ActiveJob::Login));
        tx.send(Event::LoggedIn(Err("synthetic login failure".into())))
            .unwrap();
        app.poll_events(&ctx);
        assert!(!app.pending_feed_refresh);
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert_eq!(app.error.as_deref(), Some("synthetic login failure"));
        let refresh = app.feed_owner.as_ref().unwrap().cancellation();
        app.close_settings(&ctx);
        assert!(app.owns_feed(&refresh));
    }

    #[test]
    fn input_activity_recognizes_pointer_keyboard_wheel_touch_and_text() {
        let pos = egui::pos2(1.0, 2.0);
        for events in [
            vec![egui::Event::PointerMoved(pos)],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::Text("x".into())],
        ] {
            assert!(input_has_activity(&events));
        }
        assert!(!input_has_activity(&[]));
        assert!(!input_has_activity(&[egui::Event::WindowFocused(true)]));
    }

    #[test]
    fn close_settings_saves_only_once() {
        let ctx = egui::Context::default();
        let path = synthetic_path("close-settings");
        let mut app = FeedlessApp {
            settings_open: true,
            state_path: Some(path.clone()),
            ..Default::default()
        };
        app.close_settings(&ctx);
        assert!(!app.settings_open);
        assert!(load_state(&Some(path.clone()))
            .unwrap()
            .selected_channels
            .is_empty());
        fs::remove_file(&path).unwrap();
        app.close_settings(&ctx);
        assert!(!path.exists());
    }

    #[test]
    fn settings_row_changes_and_close_refresh_after_import_using_latest_selection() {
        for success in [false, true] {
            for empty in [false, true] {
                let ctx = egui::Context::default();
                let path = synthetic_path("pending-feed");
                let (tx, rx) = mpsc::channel();
                let old_owner = FeedOwnerHandle::new();
                let old_cancelled = old_owner.cancellation();
                let mut app = FeedlessApp {
                    settings_open: true,
                    active_job: Some(ActiveJob::Subscriptions),
                    event_rx: Some(rx),
                    feed_owner: Some(old_owner),
                    selected_channels: HashSet::from(["invalid/old".into()]),
                    videos: vec![synthetic_video("old feed")],
                    state_path: Some(path.clone()),
                    ..Default::default()
                };
                app.move_settings_channel("invalid/old".into(), true);
                if !empty {
                    app.move_settings_channel("invalid/latest".into(), false);
                }
                assert!(app.pending_feed_refresh);
                assert!(old_cancelled.load(Ordering::Relaxed));
                assert_eq!(app.active_job, Some(ActiveJob::Subscriptions));
                app.close_settings(&ctx);
                app.close_settings(&ctx);
                assert!(!app.settings_open);
                assert!(app.pending_feed_refresh);
                let result = if success {
                    Ok(vec![Subscription {
                        channel_id: "invalid/latest".into(),
                        title: "Latest".into(),
                        description: String::new(),
                        thumbnail_url: None,
                    }])
                } else {
                    Err("synthetic import failure".into())
                };
                tx.send(Event::Subscriptions(result))
                    .expect("refresh must preserve the import receiver");
                app.poll_events(&ctx);
                assert!(!app.pending_feed_refresh);
                if empty {
                    assert!(!app.busy());
                    assert!(app.videos.is_empty());
                    let saved = load_state(&Some(path.clone())).unwrap();
                    assert!(saved.selected_channels.is_empty());
                    assert!(saved.videos.is_empty());
                    assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
                    assert_eq!(app.error.is_some(), !success);
                } else {
                    assert_eq!(app.active_job, Some(ActiveJob::Feed));
                    assert!(tx.send(Event::Subscriptions(Err("late".into()))).is_err());
                    let owner = app.feed_owner.as_ref().unwrap().cancellation();
                    app.load_feed(&ctx);
                    assert!(app.owns_feed(&owner));
                    let rx = app.event_rx.as_ref().unwrap();
                    let Event::Feed {
                        owner: received,
                        result,
                    } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
                    else {
                        panic!("expected one feed launch")
                    };
                    assert!(Arc::ptr_eq(&owner, &received));
                    let (feed, selected) = result.unwrap();
                    assert_eq!(selected, ["invalid/latest"]);
                    assert_eq!((feed.successful_channels, feed.failed_channels), (0, 1));
                    assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
                }
                if path.exists() {
                    fs::remove_file(path).unwrap();
                }
            }
        }
    }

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
                    active_job: job,
                    feed_owner: has_owner.then(FeedOwnerHandle::new),
                    ..Default::default()
                };
                let cancelled = app.feed_owner.as_ref().map(FeedOwnerHandle::cancellation);
                app.cancel_feed();
                assert!(app.feed_owner.is_none());
                assert_eq!(app.active_job, job.filter(|job| *job != ActiveJob::Feed));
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
            active_job: Some(ActiveJob::Subscriptions),
            event_rx: Some(rx),
            selected_channels: HashSet::from(["invalid/channel".into()]),
            videos: vec![synthetic_video("cached")],
            ..Default::default()
        };
        tx.send(Event::Subscriptions(Err("import failed".into())))
            .unwrap();
        app.poll_events(&egui::Context::default());
        assert!(!app.busy());
        assert!(!app.pending_feed_refresh);
        assert!(app.feed_owner.is_none());
        assert_eq!(app.videos[0].title, "cached");
        assert_eq!(app.error.as_deref(), Some("import failed"));
        assert!(app.event_rx.as_ref().unwrap().try_recv().is_err());
    }

    #[test]
    fn successful_import_refreshes_once_without_pending_demand() {
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            active_job: Some(ActiveJob::Subscriptions),
            event_rx: Some(rx),
            selected_channels: HashSet::from(["invalid/channel".into()]),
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
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert!(!app.pending_feed_refresh);
        assert!(tx.send(Event::Subscriptions(Err("late".into()))).is_err());
        let rx = app.event_rx.as_ref().unwrap();
        let Event::Feed { owner, result } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected feed")
        };
        assert!(app.owns_feed(&owner));
        assert_eq!(result.unwrap().1, ["invalid/channel"]);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
    }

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
                                Err(anyhow!("remote error"))
                            } else {
                                Ok(())
                            }
                        },
                        || {
                            calls.set(calls.get() | 2);
                            if cache_failure {
                                Err(anyhow!("cache error"))
                            } else {
                                Ok(())
                            }
                        },
                        || {
                            calls.set(calls.get() | 4);
                            if credential_failure {
                                Err(anyhow!("credential error"))
                            } else {
                                Ok(())
                            }
                        },
                    );
                    assert_eq!(calls.get(), 7);
                    let message = outcome.message().unwrap_or_default();
                    for (failed, text) in [
                        (remote_failure, "remote error"),
                        (cache_failure, "cache error"),
                        (credential_failure, "credential error"),
                    ] {
                        assert_eq!(message.contains(text), failed);
                    }
                    let (tx, rx) = mpsc::channel();
                    let mut app = FeedlessApp {
                        active_job: Some(ActiveJob::Logout),
                        event_rx: Some(rx),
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
        let (profile_tx, profile_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let mut app = settings_app(3);
        app.session = Some(Session::new("old session".into()));
        app.profile = Profile {
            name: "old account".into(),
            photo_url: Some("old photo".into()),
        };
        app.profile_rx = Some(profile_rx);
        app.subscriptions_imported = true;
        app.videos.push(synthetic_video("old video"));
        app.images.insert_texture("account", image);
        app.pending_feed_refresh = true;
        app.preferences.theme = Theme::LightRose;
        app.preference_error = Some("preference error".into());
        app.client = Some(OAuthClient {
            client_id: "retained client".into(),
            client_secret: "retained secret".into(),
        });
        let path = synthetic_path("reset");
        app.state_path = Some(path.clone());
        app.header_logo = Some(logo);
        app.event_rx = Some(rx);
        app.active_job = Some(ActiveJob::Login);
        app.notice = Some("transition notice".into());
        let gate = app.metadata_gate.clone();
        let screen = app.screen;
        app.reset_account();
        assert!(app.session.is_none());
        assert!(app.profile_rx.is_none());
        assert!(profile_tx
            .send(Event::Profile {
                refresh_token: "old session".into(),
                result: Ok(Profile::default())
            })
            .is_err());
        assert_eq!(app.profile.name, "YouTube");
        assert!(app.profile.photo_url.is_none());
        assert!(app.subscriptions.is_empty());
        assert!(!app.subscriptions_imported);
        assert!(app.selected_channels.is_empty());
        assert!(app.videos.is_empty());
        assert!(!app.pending_feed_refresh);
        assert!(ctx.tex_manager().read().meta(image_id).is_none());
        assert_eq!(app.header_logo.as_ref().unwrap().id(), logo_id);
        assert_eq!(app.preferences.theme, Theme::LightRose);
        assert_eq!(app.preference_error.as_deref(), Some("preference error"));
        assert_eq!(app.client.as_ref().unwrap().client_id, "retained client");
        assert_eq!(
            app.client.as_ref().unwrap().client_secret,
            "retained secret"
        );
        assert_eq!(app.state_path.as_ref(), Some(&path));
        assert!(Arc::ptr_eq(&app.metadata_gate, &gate));
        assert_eq!(app.active_job, Some(ActiveJob::Login));
        assert_eq!(app.screen, screen);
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
                2 => {
                    Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "bad/id"}}]}))
                }
                _ => panic!("unexpected page"),
            }
        });
        assert_eq!(calls, 2);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("invalid channel ID"));

        let path = synthetic_path("invalid-subscription-id");
        let (tx, rx) = mpsc::channel();
        let mut app = settings_app(3);
        app.subscriptions_imported = true;
        app.videos.push(synthetic_video("cached"));
        app.state_path = Some(path.clone());
        app.persist_cache();
        assert!(app.error.is_none());
        let state = serde_json::to_value(app.local_state()).unwrap();
        let saved = fs::read(&path).unwrap();
        app.active_job = Some(ActiveJob::Subscriptions);
        app.event_rx = Some(rx);
        assert!(!app.pending_feed_refresh);
        tx.send(Event::Subscriptions(Err(error.clone()))).unwrap();
        app.poll_events(&egui::Context::default());
        assert_eq!(serde_json::to_value(app.local_state()).unwrap(), state);
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(app.error.as_deref(), Some(error.as_str()));
        assert!(!app.busy());
        assert!(!app.pending_feed_refresh);
        assert!(app.feed_owner.is_none());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn profile_result_survives_replaced_feed_receiver_without_clearing_busy() {
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            session: Some(Session::new("synthetic-session".into())),
            profile_rx: Some(rx),
            active_job: Some(ActiveJob::Feed),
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
        assert_eq!(app.profile.name, "Viewer");
        assert_eq!(
            app.profile.photo_url.as_deref(),
            Some("https://example.com/photo.png")
        );
        assert!(app.busy());
        tx.send(Event::Profile {
            refresh_token: "old-session".into(),
            result: Ok(Profile::default()),
        })
        .unwrap();
        app.poll_events(&egui::Context::default());
        assert_eq!(app.profile.name, "Viewer");
    }

    #[test]
    fn profile_refresh_failure_preserves_cached_account_and_feed_work() {
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            session: Some(Session::new("session".into())),
            profile: Profile {
                name: "Cached account".into(),
                photo_url: Some("https://example.com/cached.png".into()),
            },
            profile_rx: Some(rx),
            active_job: Some(ActiveJob::Feed),
            ..Default::default()
        };
        tx.send(Event::Profile {
            refresh_token: "session".into(),
            result: Err("offline".into()),
        })
        .unwrap();
        app.poll_events(&egui::Context::default());
        assert_eq!(app.profile.name, "Cached account");
        assert_eq!(
            app.profile.photo_url.as_deref(),
            Some("https://example.com/cached.png")
        );
        assert!(app.busy());
        assert!(app.error.is_none());

        let mut unauthenticated = FeedlessApp {
            active_job: Some(ActiveJob::Feed),
            ..Default::default()
        };
        unauthenticated.load_profile(&egui::Context::default());
        assert!(unauthenticated.profile_rx.is_none());
        assert!(unauthenticated.busy());
    }

    #[test]
    fn cached_feed_restores_legacy_selections_without_auth_or_catalog() {
        let state: LocalState =
            serde_json::from_str(r#"{"selected_channels":["legacy-channel"]}"#).unwrap();
        let mut app = FeedlessApp::default();
        app.restore_state(state);
        assert!(app.selected_channels.contains("legacy-channel"));
        assert!(!app.subscriptions_imported);
        assert!(app.subscriptions.is_empty());
        assert!(app.session.is_none());
        assert_eq!(app.screen, Screen::Feed);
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
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![cached],
            event_rx: Some(rx),
            feed_owner: Some(owner),
            state_path: Some(path.clone()),
            active_job: Some(ActiveJob::Feed),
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
        for videos in [&app.videos, &saved.videos] {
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
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let mut app = FeedlessApp {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![video],
            event_rx: Some(rx),
            active_job: Some(ActiveJob::Feed),
            feed_owner: Some(owner),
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
        assert_eq!(app.videos[0].title, "previous");
        assert!(app.notice.is_none());

        merge_video_metadata(
            &mut app.videos,
            vec![VideoMetadata {
                video_id: "stale-video".into(),
                duration: Some(30),
                view_count: Some(100),
            }],
        );
        assert_eq!(app.videos[0].duration, None);
        assert!(!same_selection(
            &app.selected_channels,
            &["another-channel".into()]
        ));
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
        // invalid channel IDs exercise the RSS worker without any HTTP requests.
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
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let app = FeedlessApp {
            event_rx: Some(rx),
            feed_owner: Some(owner),
            ..Default::default()
        };
        assert!(!cancellation.load(Ordering::Relaxed));
        drop(app);
        assert!(cancellation.load(Ordering::Relaxed));
        assert!(tx.send(Event::LoggedOut(LogoutOutcome::default())).is_err());
    }

    #[test]
    fn empty_selection_cancels_metadata_and_clears_cached_feed() {
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let mut app = FeedlessApp {
            feed_owner: Some(owner),
            videos: vec![synthetic_video("previous")],
            ..Default::default()
        };
        app.load_feed(&egui::Context::default());
        assert!(cancellation.load(Ordering::Relaxed));
        assert!(app.feed_owner.is_none());
        assert!(app.videos.is_empty());
        assert!(!app.busy());
    }

    #[test]
    fn stale_same_selection_feed_and_enrichment_events_are_ignored_after_a_to_b_to_a() {
        let (tx, rx) = mpsc::channel();
        let old_owner = FeedOwnerHandle::new();
        let old_cancellation = old_owner.cancellation();
        let mut app = FeedlessApp {
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![synthetic_video("preserved")],
            event_rx: Some(rx),
            feed_owner: Some(old_owner),
            active_job: Some(ActiveJob::Feed),
            ..Default::default()
        };
        app.selected_channels = HashSet::from(["channel-b".into()]);
        app.cancel_feed();
        app.selected_channels = HashSet::from(["channel-a".into()]);
        let current_owner = FeedOwnerHandle::new();
        let current_cancellation = current_owner.cancellation();
        app.feed_owner = Some(current_owner);
        app.active_job = Some(ActiveJob::Feed);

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
        assert_eq!(app.videos[0].title, "current feed");
        assert_eq!(app.videos[0].duration, Some(30));
        assert_eq!(app.videos[0].view_count, Some(40));
        assert_eq!(app.error, None);
        assert!(!app.busy());
    }

    #[test]
    fn subscription_pruning_cancels_feed_and_clears_removed_channel_videos() {
        let (tx, rx) = mpsc::channel();
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let mut app = FeedlessApp {
            subscriptions: vec![Subscription {
                channel_id: "channel-a".into(),
                title: "A".into(),
                description: String::new(),
                thumbnail_url: None,
            }],
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: vec![synthetic_video("removed")],
            event_rx: Some(rx),
            feed_owner: Some(owner),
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
        assert!(app.selected_channels.is_empty());
        assert!(app.videos.is_empty());
        assert!(app.feed_owner.is_none());
    }

    #[test]
    fn replacing_feed_receiver_discards_late_results_after_logout_or_refresh() {
        let (late_tx, late_rx) = mpsc::channel();
        let (current_tx, current_rx) = mpsc::channel();
        let old_owner = FeedOwnerHandle::new();
        let old_cancellation = old_owner.cancellation();
        let current_owner = FeedOwnerHandle::new();
        let current_cancellation = current_owner.cancellation();
        let mut app = FeedlessApp {
            videos: vec![synthetic_video("current")],
            event_rx: Some(late_rx),
            feed_owner: Some(old_owner),
            ..Default::default()
        };
        app.cancel_feed();
        app.event_rx = Some(current_rx);
        app.feed_owner = Some(current_owner);
        assert!(late_tx
            .send(Event::Enriched {
                owner: old_cancellation,
                selected: vec![],
                videos: vec![]
            })
            .is_err());
        assert!(!current_cancellation.load(Ordering::Relaxed));
        drop(current_tx);
        app.poll_events(&egui::Context::default());
        assert_eq!(app.videos[0].title, "current");
    }

    #[test]
    fn video_ids_reject_url_and_script_injection() {
        assert!(validate_video_id("Abc_-012345").is_ok());
        for id in [
            "",
            "short",
            "Abc_-0123456",
            "abc?x=12345",
            "abcdefghij/",
            "abcdefghij'",
            "abcdefghij\n",
            "ébcdefghij",
        ] {
            assert!(validate_video_id(id).is_err(), "accepted {id:?}");
        }
        let mut app = FeedlessApp::default();
        let mut video = synthetic_video("example");
        video.video_id = "bad?url".into();
        app.open_video(&video, &egui::Context::default());
        assert!(app.playing.is_none());
        assert!(app.error.unwrap().contains("Invalid YouTube video ID"));
    }

    #[test]
    fn f5_waits_until_settings_finish_closing() {
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            settings_open: true,
            ..Default::default()
        };
        assert!(!feed_shortcuts_enabled(app.screen, app.settings_visible()));
        app.settings_open = false;
        app.settings_visibility = 0.01;
        assert!(!feed_shortcuts_enabled(app.screen, app.settings_visible()));
        app.settings_visibility = 0.0;
        assert!(feed_shortcuts_enabled(app.screen, app.settings_visible()));
        app.screen = Screen::Login;
        assert!(!feed_shortcuts_enabled(app.screen, app.settings_visible()));
        app.settings_open = true;
        assert!(!feed_shortcuts_enabled(app.screen, app.settings_visible()));
    }

    #[test]
    fn load_feed_busy_guard_preserves_existing_work() {
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let mut app = FeedlessApp {
            feed_owner: Some(owner),
            session: Some(Session::new(String::new())),
            selected_channels: HashSet::from(["example-channel".into()]),
            active_job: Some(ActiveJob::Feed),
            notice: Some("existing work".into()),
            ..Default::default()
        };
        app.load_feed(&egui::Context::default());
        assert!(app.busy());
        assert_eq!(app.notice.as_deref(), Some("existing work"));
        assert!(app.error.is_none());
        assert!(app.event_rx.is_none());
        assert!(!cancellation.load(Ordering::Relaxed));
    }

    #[test]
    fn in_main_playback_persists_and_settings_opens_over_it() {
        let ctx = egui::Context::default();
        let path = synthetic_path("in-main-playback");
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            state_path: Some(path.clone()),
            playing: Some(synthetic_video("playing")),
            playback: Some(PlaybackState {
                cancel: Arc::new(AtomicBool::new(false)),
                result: None,
                media: None,
                subscriber_count: None,
                fullscreen: false,
                last_progress_save: None,
                progress_anchor: None,
                started_ms: 0,
            }),
            ..Default::default()
        };
        app.persist_cache();
        assert!(path.exists());
        app.save_preferences();
        assert!(app.preference_error.is_none());
        assert!(preferences_path(&app.state_path).unwrap().exists());
        app.open_settings(&ctx);
        assert!(app.settings_open);
        assert!(
            app.playback.is_some() && app.playing.is_some(),
            "settings must overlay the player, not close it"
        );
        assert!(app.client.is_none());
        let preferences = preferences_path(&app.state_path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_file(preferences).unwrap();
    }

    #[test]
    fn replaced_stream_results_cannot_override_the_current_request() {
        let ctx = egui::Context::default();
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("playing")),
            playback: Some(PlaybackState {
                cancel: Arc::new(AtomicBool::new(false)),
                result: None,
                media: None,
                subscriber_count: None,
                fullscreen: false,
                last_progress_save: None,
                progress_anchor: None,
                started_ms: 0,
            }),
            ..Default::default()
        };
        let (old_tx, old_rx) = mpsc::channel();
        let (new_tx, new_rx) = mpsc::channel();
        let state = app.playback.as_mut().unwrap();
        let previous_cancel = state.cancel.clone();
        state.result = Some(old_rx);
        state.stop();
        state.cancel = Arc::new(AtomicBool::new(false));
        state.result = Some(new_rx);
        assert!(previous_cancel.load(Ordering::Acquire));
        assert!(old_tx.send(Err("stale".into())).is_err());
        new_tx.send(Err("current".into())).unwrap();
        app.poll_playback(&ctx);
        assert_eq!(app.error.as_deref(), Some("current"));
        assert!(app.playback.as_ref().unwrap().result.is_none());
        assert!(!app
            .playback
            .as_ref()
            .unwrap()
            .cancel
            .load(Ordering::Acquire));
    }

    #[test]
    fn cookie_preferences_round_trip_without_entering_the_feed_cache() {
        let directory = synthetic_path("cookies-preference").with_extension("");
        let mut app = FeedlessApp {
            state_path: Some(directory.join("state.json")),
            ..Default::default()
        };
        app.preferences.cookie_setup_completed = true;
        for source in [
            crate::stream::CookieSource::ConnectedBrowser,
            crate::stream::CookieSource::File(directory.join("external-cookies.txt")),
        ] {
            app.preferences.cookies = source;
            app.save_preferences();
            assert!(app.preference_error.is_none());
            assert_eq!(
                load_preferences(&app.state_path).unwrap().cookies,
                app.preferences.cookies
            );
            assert!(
                load_preferences(&app.state_path)
                    .unwrap()
                    .cookie_setup_completed
            );
        }
        let cache = serde_json::to_value(app.local_state()).unwrap();
        assert!(cache.get("cookies").is_none());
        assert!(cache.get("remember_connected_cookies").is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cookie_setup_result_is_independent_of_feed_work_and_cancelled_on_drop() {
        let directory = synthetic_path("cookie-setup").with_extension("");
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut app = FeedlessApp {
            state_path: Some(directory.join("state.json")),
            preferences: Preferences {
                cookies: crate::stream::CookieSource::Edge,
                ..Default::default()
            },
            active_job: Some(ActiveJob::Feed),
            cookie_setup: Some(super::CookieSetup {
                cancel: cancel.clone(),
                result,
            }),
            ..Default::default()
        };
        app.save_preferences();
        app.poll_cookie_setup();
        assert!(app.cookie_setup.is_some());
        assert_eq!(app.preferences.cookies, crate::stream::CookieSource::Edge);
        tx.send(Ok(
            "Load the connector from the opened folder in edge://extensions, then retry playback."
                .into(),
        ))
        .unwrap();
        app.poll_cookie_setup();
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert!(app.cookie_setup.is_none());
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .starts_with("Load the connector"));
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(
            app.preferences.cookies,
            crate::stream::CookieSource::ConnectedBrowser
        );
        assert!(app.preference_error.is_none());
        assert_eq!(
            load_preferences(&app.state_path).unwrap().cookies,
            app.preferences.cookies
        );

        app.preferences.cookies = crate::stream::CookieSource::Edge;
        app.save_preferences();
        let saved = fs::read(preferences_path(&app.state_path).unwrap()).unwrap();
        let (tx, result) = mpsc::channel();
        app.cookie_setup = Some(super::CookieSetup {
            cancel: Arc::new(AtomicBool::new(false)),
            result,
        });
        tx.send(Err("synthetic setup failure".into())).unwrap();
        app.poll_cookie_setup();
        assert_eq!(app.error.as_deref(), Some("synthetic setup failure"));
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert_eq!(app.preferences.cookies, crate::stream::CookieSource::Edge);
        assert_eq!(
            fs::read(preferences_path(&app.state_path).unwrap()).unwrap(),
            saved
        );

        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.cookie_setup = Some(super::CookieSetup {
            cancel: cancel.clone(),
            result,
        });
        cancel.store(true, Ordering::Release);
        tx.send(Ok("synthetic late success".into())).unwrap();
        app.poll_cookie_setup();
        assert!(app.cookie_setup.is_none());
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert_eq!(app.preferences.cookies, crate::stream::CookieSource::Edge);
        assert_eq!(
            fs::read(preferences_path(&app.state_path).unwrap()).unwrap(),
            saved
        );
        assert!(!app
            .notice
            .as_deref()
            .unwrap()
            .contains("synthetic late success"));
        fs::remove_dir_all(directory).unwrap();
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
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(value.as_object().unwrap().len(), 5);
            assert_eq!(value["cookies"], "DefaultBrowser");
            assert_eq!(value["cookie_setup_completed"], false);
            assert_eq!(value["volume"], serde_json::Value::Null);
            assert_eq!(value["discord_presence"], false);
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
    fn theme_preferences_do_not_change_cache_and_survive_logout_cleanup() {
        let directory = synthetic_path("theme-logout").with_extension("");
        let state = directory.join("state.json");
        let ctx = egui::Context::default();
        let mut app = settings_app(3);
        app.state_path = Some(state.clone());
        app.videos.push(synthetic_video("cached video"));
        app.persist_cache();
        let original = fs::read(&state).unwrap();
        app.set_theme(&ctx, Theme::LightRose);
        assert_eq!(fs::read(&state).unwrap(), original);
        assert_eq!(load_state(&app.state_path).unwrap().videos.len(), 1);
        app.persist_cache();
        let preferences = preferences_path(&app.state_path).unwrap();
        let saved_preferences = fs::read(&preferences).unwrap();
        fs::write(state.with_extension("tmp"), b"unfinished cache").unwrap();
        clear_saved_feed(&state).unwrap();
        assert!(!state.exists());
        assert!(!state.with_extension("tmp").exists());
        let (tx, rx) = mpsc::channel();
        app.event_rx = Some(rx);
        tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
        app.poll_events(&ctx);
        assert_eq!(app.preferences.theme, Theme::LightRose);
        assert_eq!(fs::read(&preferences).unwrap(), saved_preferences);
        assert_eq!(
            load_preferences(&app.state_path).unwrap().theme,
            Theme::LightRose
        );
        assert_eq!(app.screen, Screen::Login);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn row_changes_during_import_request_feed_even_if_settings_stay_open() {
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        let mut app = settings_app(3);
        app.active_job = Some(ActiveJob::Subscriptions);
        app.event_rx = Some(rx);
        app.move_settings_channel("channel-0".into(), true);
        app.move_settings_channel("channel-2".into(), true);
        tx.send(Event::Subscriptions(Err("synthetic import failure".into())))
            .unwrap();
        app.poll_events(&ctx);
        assert!(app.settings_open);
        assert!(app.selected_channels.is_empty());
        assert!(app.videos.is_empty());
        assert!(!app.pending_feed_refresh);
        assert!(!app.busy());
        assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
        assert_eq!(app.error.as_deref(), Some("synthetic import failure"));
    }

    #[test]
    fn settings_preserves_player_state_and_logout_clears_it() {
        let mut app = FeedlessApp {
            playing: Some(synthetic_video("example")),
            ..Default::default()
        };
        app.open_settings(&egui::Context::default());
        assert!(app.settings_open);
        assert!(app.playing.is_some(), "settings must overlay the player");
        let (tx, rx) = mpsc::channel();
        app.playing = Some(synthetic_video("example"));
        app.profile = Profile {
            name: "Example Channel".into(),
            photo_url: Some("https://example.com/avatar.png".into()),
        };
        app.event_rx = Some(rx);
        tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
        app.poll_events(&egui::Context::default());
        assert!(app.playing.is_none());
        assert!(!app.settings_open);
        assert!(app.profile.photo_url.is_none());
        assert_eq!(app.profile.name, "YouTube");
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
        app.restore_sign_in(Err(anyhow!("synthetic credential error")), || {
            crate::storage::load_client(&path)
        });
        assert_eq!(app.client.as_ref().unwrap().client_id, "local-client");
        assert!(app.session.is_none());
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
        assert_eq!(app.client.as_ref().unwrap().client_id, "saved-client");
        assert_eq!(app.session.as_ref().unwrap().refresh_token, "saved-refresh");
        assert_eq!(app.screen, Screen::Feed);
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
            assert_eq!(app.client.unwrap().client_id, "saved-client");
            assert_eq!(app.session.is_some(), !refresh.is_empty());
            assert_eq!(app.screen == Screen::Feed, !refresh.is_empty());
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
                Err(anyhow!("synthetic credential error"))
            } else {
                Ok(None)
            };
            app.restore_sign_in(credentials, || {
                Err(anyhow!(
                    "Could not resolve executable path for OAuth client configuration: synthetic failure"
                ))
            });
            let message = app.error.unwrap();
            assert!(message.contains("Could not resolve executable path"));
            assert!(message.contains(if credential_failure {
                "Could not read saved sign-in: synthetic credential error"
            } else {
                "Could not read saved feed: synthetic cache error"
            }));
            assert!(app.client.is_none());
            assert!(app.session.is_none());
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
        assert!(app.client.is_none());
        assert!(app.session.is_none());
        assert!(app.error.is_none());
        assert_eq!(app.screen, Screen::Feed);
        assert!(app.selected_channels.contains("channel-a"));
        assert_eq!(app.videos[0].title, "cached without OAuth");
        let ctx = egui::Context::default();
        app.open_settings(&ctx);
        assert!(app.settings_open);
        assert!(!app.busy());
        assert!(app.event_rx.is_none());
        assert!(app.error.is_none());
        assert_eq!(app.videos[0].title, "cached without OAuth");
        app.settings_open = false;
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        app.feed_owner = Some(owner);
        app.active_job = Some(ActiveJob::Feed);
        app.open_settings(&ctx);
        assert!(app.owns_feed(&cancellation));
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        assert!(app.error.is_none());
        assert!(app.modal_visible());
    }

    #[test]
    fn logout_returns_to_login_and_retains_client() {
        let (tx, rx) = mpsc::channel();
        let client = OAuthClient {
            client_id: "test.apps.googleusercontent.com".into(),
            client_secret: "test-secret".into(),
        };
        let mut app = FeedlessApp {
            client: Some(client.clone()),
            screen: Screen::Feed,
            event_rx: Some(rx),
            ..Default::default()
        };
        tx.send(Event::LoggedOut(LogoutOutcome::default()))
            .expect("send logout event");

        app.poll_events(&egui::Context::default());

        assert_eq!(app.screen, Screen::Login);
        assert_eq!(
            app.client.map(|value| value.client_id),
            Some(client.client_id)
        );
        assert!(!app.cleanup_pending);
    }
}
