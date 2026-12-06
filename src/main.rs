#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use rand::{distributions::Alphanumeric, Rng};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

mod images;
#[cfg(target_os = "windows")]
mod player;
mod rss;

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";
const CARD_GAP: f32 = 18.0;
const HEADER_HEIGHT: f32 = 64.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Profile {
    name: String,
    photo_url: Option<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "YouTube".into(),
            photo_url: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OAuthClient {
    client_id: String,
    client_secret: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct LocalState {
    #[serde(default)]
    selected_channels: Vec<String>,
    #[serde(default)]
    subscriptions: Option<Vec<Subscription>>,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    videos: Vec<Video>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Theme {
    DarkBlue,
    DarkTeal,
    DarkAmber,
    DarkRose,
    LightViolet,
    LightBlue,
    LightTeal,
    LightAmber,
    LightRose,
    #[default]
    #[serde(other)]
    DarkViolet,
}

struct Palette {
    name: &'static str,
    dark: bool,
    background: Color32,
    accent: Color32,
}

impl Theme {
    const ALL: [Self; 10] = [
        Self::LightViolet,
        Self::LightBlue,
        Self::LightTeal,
        Self::LightAmber,
        Self::LightRose,
        Self::DarkViolet,
        Self::DarkBlue,
        Self::DarkTeal,
        Self::DarkAmber,
        Self::DarkRose,
    ];

    fn palette(self) -> Palette {
        let (name, dark, background, accent) = match self {
            Self::DarkViolet => ("Dark violet", true, [17, 17, 17], [180, 78, 255]),
            Self::DarkBlue => ("Dark blue", true, [15, 20, 29], [100, 170, 255]),
            Self::DarkTeal => ("Dark teal", true, [14, 23, 22], [65, 205, 173]),
            Self::DarkAmber => ("Dark amber", true, [25, 21, 15], [245, 186, 75]),
            Self::DarkRose => ("Dark rose", true, [26, 17, 21], [247, 125, 163]),
            Self::LightViolet => ("Light violet", false, [252, 250, 255], [112, 48, 180]),
            Self::LightBlue => ("Light blue", false, [248, 251, 255], [30, 93, 185]),
            Self::LightTeal => ("Light teal", false, [247, 253, 251], [0, 112, 96]),
            Self::LightAmber => ("Light amber", false, [255, 252, 245], [142, 88, 0]),
            Self::LightRose => ("Light rose", false, [255, 249, 251], [176, 48, 86]),
        };
        Palette {
            name,
            dark,
            background: Color32::from_rgb(background[0], background[1], background[2]),
            accent: Color32::from_rgb(accent[0], accent[1], accent[2]),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    theme: Theme,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Credentials {
    client: OAuthClient,
    refresh_token: String,
}

const CREDENTIAL_SERVICE: &str = "feedless-yt";
const CREDENTIAL_USER: &str = "google-session";

#[derive(Clone, Debug)]
struct Session {
    refresh_token: String,
    access_token: Arc<Mutex<Option<(String, Instant)>>>,
}

impl Session {
    fn new(refresh_token: String) -> Self {
        Self {
            refresh_token,
            access_token: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Subscription {
    channel_id: String,
    title: String,
    description: String,
    thumbnail_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Video {
    video_id: String,
    #[serde(default)]
    channel_id: String,
    title: String,
    channel_title: String,
    published_at: DateTime<Utc>,
    thumbnail_url: Option<String>,
    #[serde(default)]
    duration: Option<u64>,
    #[serde(default)]
    view_count: Option<u64>,
}

#[derive(Clone, Debug)]
struct VideoMetadata {
    video_id: String,
    duration: Option<u64>,
    view_count: Option<u64>,
}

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

#[derive(Default)]
struct FeedlessApp {
    client: Option<OAuthClient>,
    session: Option<Session>,
    profile: Profile,
    images: images::ImageCache,
    header_logo: Option<egui::TextureHandle>,
    playing: Option<Video>,
    player_bounds: Option<egui::Rect>,
    #[cfg(target_os = "windows")]
    player: Option<player::Player>,
    subscriptions: Vec<Subscription>,
    subscriptions_imported: bool,
    selected_channels: HashSet<String>,
    videos: Vec<Video>,
    event_rx: Option<Receiver<Event>>,
    profile_rx: Option<Receiver<Event>>,
    screen: Screen,
    error: Option<String>,
    preference_error: Option<String>,
    notice: Option<String>,
    profile_open: bool,
    settings_open: bool,
    settings_selection: HashSet<String>,
    active_job: Option<ActiveJob>,
    pending_feed_refresh: bool,
    state_path: Option<PathBuf>,
    preferences: Preferences,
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

impl FeedlessApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_ui(&cc.egui_ctx);
        let mut app = Self {
            screen: Screen::Login,
            ..Default::default()
        };
        let path = state_path();
        app.state_path = path.clone();
        match load_state(&path) {
            Ok(state) => app.restore_state(state),
            Err(error) => app.error = Some(format!("Could not read saved feed: {error}")),
        }
        let client_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("google_secret.json");
        app.restore_sign_in(load_credentials(), &client_path);
        app.restore_preferences(&cc.egui_ctx);
        app.load_profile(&cc.egui_ctx);
        if !app.selected_channels.is_empty() {
            app.load_feed(&cc.egui_ctx);
        }
        app
    }

    fn restore_sign_in(&mut self, credentials: Result<Option<Credentials>>, client_path: &Path) {
        match credentials {
            Ok(Some(credentials)) => {
                self.client = Some(credentials.client);
                if !credentials.refresh_token.is_empty() {
                    self.session = Some(Session::new(credentials.refresh_token));
                    self.screen = Screen::Feed;
                }
            }
            Ok(None) => {}
            Err(error) => self.error = Some(format!("Could not read saved sign-in: {error}")),
        }
        if self.client.is_none() && client_path.exists() {
            match load_client(client_path) {
                Ok(client) => self.client = Some(client),
                Err(error) => {
                    self.error.get_or_insert_with(|| error.to_string());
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
        }
    }

    fn persist_cache(&mut self) {
        if let Some(path) = &self.state_path {
            if let Err(error) = save_json(path, &self.local_state()) {
                self.error = Some(format!("Could not save app data: {error}"));
            }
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
                self.preference_error = Some(format!("Could not read theme preferences: {error}"));
            }
        }
        apply_theme(ctx, self.preferences.theme);
    }

    fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.preferences.theme = theme;
        apply_theme(ctx, theme);
        self.preference_error = preferences_path(&self.state_path)
            .ok_or_else(|| anyhow!("app data directory is unavailable"))
            .and_then(|path| save_json(&path, &self.preferences))
            .err()
            .map(|error| format!("Could not save theme preferences: {error}"));
        ctx.request_repaint();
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
        self.settings_selection.clear();
        self.videos.clear();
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
                    match result {
                        Ok((session, access_token)) => {
                            self.reset_account();
                            self.session = Some(session);
                            self.screen = Screen::Feed;
                            self.notice =
                                Some("Connected to YouTube. Loading subscriptions…".into());
                            self.error = None;
                            self.persist_cache();
                            self.load_profile(ctx);
                            self.load_subscriptions_with_access(access_token, ctx);
                        }
                        Err(message) => self.error = Some(message),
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
                            self.settings_selection.retain(|id| {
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
                        Err(message) => self.error = Some(message),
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
                                self.notice = Some("Couldn't refresh any selected channels; keeping the previous feed.".into());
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
                                self.notice = (feed.failed_channels > 0).then(|| {
                                    format!(
                                        "{} channel{} couldn't be refreshed.",
                                        feed.failed_channels,
                                        if feed.failed_channels == 1 { "" } else { "s" }
                                    )
                                });
                                self.error = None;
                                self.persist_cache();
                            }
                        }
                        Ok(_) => self.load_feed(ctx),
                        Err(message) => self.error = Some(message),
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
                    self.error = outcome.message();
                    self.notice = self
                        .error
                        .is_none()
                        .then(|| "Signed out and cleared local app data.".into());
                }
            }
        }
        if had_events {
            ctx.request_repaint();
        }
    }

    fn login(&mut self) {
        let Some(client) = self.client.clone() else {
            self.error = Some("OAuth client configuration is unavailable.".into());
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
        self.notice = Some("Opening Google sign-in in your browser…".into());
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
            self.error = Some("Sign in to refresh your subscriptions.".into());
            return;
        };
        if self.busy() {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error = Some("OAuth client is unavailable. Please sign in again.".into());
            return;
        };
        self.cancel_feed();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.active_job = Some(ActiveJob::Subscriptions);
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
            self.notice = Some("Choose channels in Settings to build your feed.".into());
            return;
        }
        self.cancel_feed();
        let owner = FeedOwnerHandle::new();
        let cancellation = owner.cancellation();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.feed_owner = Some(owner);
        self.active_job = Some(ActiveJob::Feed);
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
        self.notice = Some("Signing out and clearing local data…".into());
        spawn_logout(refresh, self.state_path.clone().unwrap_or_default(), tx);
    }

    fn retain_images(&mut self) {
        self.images.retain(
            self.videos
                .iter()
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
            self.player = None;
        }
        self.playing = None;
        self.player_bounds = None;
    }

    fn open_settings(&mut self) {
        self.close_player();
        self.profile_open = false;
        if !self.settings_open {
            self.settings_selection = self.selected_channels.clone();
        }
        self.settings_open = true;
    }

    fn open_video(&mut self, video: &Video) {
        if let Err(error) = validate_video_id(&video.video_id) {
            self.error = Some(error.to_string());
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.close_player();
            self.playing = Some(video.clone());
        }
        #[cfg(not(target_os = "windows"))]
        if let Err(error) = webbrowser::open(&format!(
            "https://www.youtube.com/watch?v={}",
            video.video_id
        )) {
            self.error = Some(format!("Could not open video: {error}"));
        }
    }

    #[cfg(target_os = "windows")]
    fn sync_player(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let (Some(video), Some(bounds)) = (&self.playing, self.player_bounds) else {
            self.player = None;
            return;
        };
        let result = if let Some(player) = &mut self.player {
            player.set_bounds(bounds, ctx.zoom_factor(), !self.profile_open)
        } else if self.profile_open {
            return;
        } else {
            player::Player::new(
                frame,
                ctx,
                &video.video_id,
                bounds,
                &self.preferences.theme.palette(),
            )
            .map(|player| {
                self.player = Some(player);
            })
        };
        if let Err(error) = result {
            self.close_player();
            self.error = Some(format!("Could not open the in-app player: {error}"));
            ctx.request_repaint();
        }
    }
}

impl eframe::App for FeedlessApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);
        self.images.poll(ctx);
        let refresh = ctx.input(|input| input.key_pressed(egui::Key::F5));
        #[cfg(target_os = "windows")]
        let refresh = refresh
            | self
                .player
                .as_ref()
                .is_some_and(player::Player::take_refresh_request);
        if refresh && feed_shortcuts_enabled(self.screen, self.settings_open) {
            self.load_feed(ctx);
        }
        self.player_bounds = None;
        self.header(ctx);
        self.central_panel(ctx);
        self.settings_popup(ctx);
        #[cfg(target_os = "windows")]
        self.sync_player(ctx, _frame);
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl FeedlessApp {
    fn central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.settings_open {
                ui.disable();
            } else {
                if let Some(error) = &self.error {
                    alert(ui, error, true);
                }
                if let Some(error) = &self.preference_error {
                    alert(ui, error, true);
                }
                if let Some(notice) = &self.notice {
                    alert(ui, notice, false);
                }
            }
            match self.screen {
                Screen::Login => self.login_view(ui),
                Screen::Feed => self.feed_view(ui, ctx),
            }
        });
    }

    fn login_view(&mut self, ui: &mut egui::Ui) {
        centered(ui, |ui| {
            ui.add_space(80.0);
            brand(ui);
            ui.add_space(20.0);
            ui.label(
                RichText::new("Your feed, intentionally smaller")
                    .size(27.0)
                    .strong(),
            );
            ui.label("Sign in to choose which subscribed channels appear here.");
            ui.add_space(22.0);
            if self.busy() {
                ui.spinner();
                ui.label("Waiting for Google sign-in…");
            } else if ui
                .add_enabled_ui(self.client.is_some(), |ui| {
                    primary_button(ui, "Log in with Google")
                })
                .inner
            {
                self.login();
            }
            ui.add_space(10.0);
            if self.cleanup_pending
                && !self.busy()
                && secondary_button(ui, "Retry clearing saved data")
            {
                self.cleanup_pending = false;
                self.start_logout(None);
            }
        });
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .exact_height(HEADER_HEIGHT)
            .show(ctx, |ui| {
                if self.settings_open {
                    ui.disable();
                }
                ui.horizontal_centered(|ui| {
                    let (logo_name, logo_bytes) = if ui.visuals().dark_mode {
                        (
                            "header logo dark",
                            include_bytes!("../assets/header-logo-dark.png").as_slice(),
                        )
                    } else {
                        (
                            "header logo",
                            include_bytes!("../assets/header-logo.png").as_slice(),
                        )
                    };
                    if self
                        .header_logo
                        .as_ref()
                        .is_some_and(|logo| logo.name() != logo_name)
                    {
                        self.header_logo = None;
                    }
                    let logo = self.header_logo.get_or_insert_with(|| {
                        let image = image::load_from_memory(logo_bytes)
                            .expect("bundled header logo")
                            .into_rgba8();
                        ctx.load_texture(
                            logo_name,
                            egui::ColorImage::from_rgba_unmultiplied(
                                [image.width() as usize, image.height() as usize],
                                image.as_raw(),
                            ),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    let title = ui.painter().layout_no_wrap(
                        "Feedless".into(),
                        egui::FontId::new(24.0, egui::FontFamily::Name("Signika".into())),
                        ui.visuals().text_color(),
                    );
                    let logo_size = Vec2::new(36.0 * logo.aspect_ratio(), 36.0);
                    let gap = 4.0;
                    let reserved = if self.screen == Screen::Feed {
                        42.0 + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                    let width = (logo_size.x + gap + title.mesh_bounds.width())
                        .min((ui.available_width() - reserved).max(0.0));
                    let (brand, response) = ui.allocate_exact_size(
                        Vec2::new(width, title.size().y.max(logo_size.y)),
                        egui::Sense::hover(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Feedless")
                    });
                    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(brand));
                    let logo_rect = egui::Rect::from_min_size(
                        egui::pos2(brand.left(), brand.center().y - logo_size.y / 2.0),
                        logo_size,
                    );
                    painter.image(
                        logo.id(),
                        logo_rect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    painter.galley(
                        egui::pos2(
                            logo_rect.right() + gap - title.mesh_bounds.left(),
                            brand.center().y - title.mesh_bounds.center().y,
                        ),
                        title,
                        ui.visuals().text_color(),
                    );
                    if self.screen != Screen::Feed {
                        self.profile_open = false;
                        return;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.profile_menu(ui, ctx);
                    });
                });
            });
    }

    fn profile_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (avatar, response) = ui.allocate_exact_size(
            Vec2::splat(42.0),
            if ui.is_enabled() {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                format!("Profile menu: {}", self.profile.name),
            )
        });
        let texture = self
            .profile
            .photo_url
            .as_deref()
            .and_then(|url| self.images.get(ctx, url));
        if let Some(texture) = texture {
            egui::Image::new(&texture)
                .rounding(21.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter()
                .circle_filled(avatar.center(), 21.0, ui.visuals().selection.bg_fill);
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&self.profile.name),
                egui::FontId::proportional(16.0),
                ui.visuals().selection.stroke.color,
            );
        }
        if response.has_focus() {
            ui.painter().circle_stroke(
                avatar.center(),
                23.0,
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
            );
        }
        let popup_id = ui.make_persistent_id("profile_menu");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup_id));
        }
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().item_spacing.y = 2.0;
                let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
                ui.set_width((200.0_f32.min(ctx.screen_rect().width() - 8.0) - margin).max(0.0));
                let dark = ui.visuals().dark_mode;
                let widgets = &mut ui.style_mut().visuals.widgets;
                widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                widgets.inactive.bg_fill = Color32::TRANSPARENT;
                widgets.inactive.bg_stroke = Stroke::NONE;
                widgets.inactive.expansion = 0.0;
                for (visuals, gray) in [
                    (&mut widgets.hovered, if dark { 40 } else { 230 }),
                    (&mut widgets.active, if dark { 55 } else { 215 }),
                ] {
                    visuals.weak_bg_fill = Color32::from_gray(gray);
                    visuals.bg_fill = Color32::from_gray(gray);
                    visuals.bg_stroke = Stroke::NONE;
                    visuals.expansion = 0.0;
                }
                if profile_menu_button(ui, "Settings", true).clicked() {
                    self.open_settings();
                    ui.memory_mut(|memory| memory.close_popup());
                }
                ui.add(egui::Separator::default().spacing(2.0));
                if profile_menu_button(ui, "Log out", !self.busy()).clicked() {
                    self.logout();
                    ui.memory_mut(|memory| memory.close_popup());
                }
            },
        );
        self.profile_open = ui.memory(|memory| memory.is_popup_open(popup_id));
        response.on_hover_text(&self.profile.name);
    }

    fn feed_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(video) = self.playing.clone() {
            ui.horizontal(|ui| {
                if secondary_button(ui, "← Back to feed") {
                    self.close_player();
                }
                ui.add(egui::Label::new(RichText::new(&video.title).strong()).truncate());
            });
            if self.playing.is_some() {
                self.player_bounds = Some(fit_player_rect(ui.available_rect_before_wrap()));
                return;
            }
        }
        if self.selected_channels.is_empty() {
            empty_state(
                ui,
                "Choose channels to shape your feed.",
                "Open Settings from your profile to get started.",
            );
            return;
        }
        if self.busy() && self.videos.is_empty() {
            centered(ui, |ui| {
                ui.add_space(120.0);
                ui.spinner();
                ui.label("Loading your selected channels…");
            });
            return;
        }
        if self.videos.is_empty() {
            empty_state(
                ui,
                "No videos found yet.",
                "Press F5 or select another channel.",
            );
            return;
        }
        let mut clicked = None;
        let (columns, width) = grid_layout(ui.available_width());
        let rows = self.videos.len().div_ceil(columns);
        let card_height = video_card_height(width);
        let pitch = card_height + CARD_GAP;
        let height = 12.0 + rows as f32 * pitch - CARD_GAP;
        // floating scrollbars leave the available width unchanged; clamp before show_rows lays out.
        let scroll_id = ui.make_persistent_id(egui::Id::new("scroll_area"));
        if let Some(mut state) = egui::scroll_area::State::load(ctx, scroll_id) {
            state.offset.y = state
                .offset
                .y
                .clamp(0.0, (height - ui.available_height()).max(0.0));
            state.store(ctx, scroll_id);
        }
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = CARD_GAP;
        let _scroll = egui::ScrollArea::vertical().show_rows(ui, card_height, rows, |ui, range| {
            // retain the scroll-away inset and full extent without constructing the remaining rows.
            ui.set_min_height(12.0 + (rows - range.start) as f32 * pitch - CARD_GAP);
            ui.add_space(12.0);
            #[cfg(test)]
            tests::record_rows(ui, range.clone(), columns, width);
            egui::Grid::new("video_grid")
                .num_columns(columns)
                .start_row(range.start)
                .spacing(Vec2::splat(CARD_GAP))
                .show(ui, |ui| {
                    let end = (range.end * columns).min(self.videos.len());
                    for (index, video) in self.videos[range.start * columns..end].iter().enumerate()
                    {
                        let creator_photo = creator_photo_url(video, &self.subscriptions);
                        if video_card(ui, video, creator_photo, &mut self.images, width) {
                            clicked = Some(video.clone());
                        }
                        if (index + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
        });
        ui.spacing_mut().item_spacing.y = spacing;
        #[cfg(test)]
        tests::record_scroll(&_scroll);
        if let Some(video) = clicked {
            self.open_video(&video);
            ctx.request_repaint();
        }
    }

    fn settings_popup(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("settings_backdrop"))
            .order(egui::Order::Middle)
            .constrain_to(screen)
            .sense(egui::Sense {
                focusable: false,
                ..egui::Sense::click()
            })
            .fixed_pos(screen.min)
            .movable(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(144));
            });
        let frame = egui::Frame::window(&ctx.style());
        let size = (screen.size() - Vec2::splat(24.0) - frame.total_margin().sum())
            .min(Vec2::new(720.0, 640.0))
            .max(Vec2::splat(1.0));
        egui::Window::new("Settings")
            .id(egui::Id::new("settings_popup"))
            .order(egui::Order::Foreground)
            .constrain(false)
            .fixed_pos(screen.center() - (size + frame.total_margin().sum()) * 0.5)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .frame(frame)
            .fixed_size(size)
            .show(ctx, |ui| {
                ui.set_min_size(size);
                self.settings_view(ui, ctx);
            });
    }

    fn settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let back = ui
            .horizontal(|ui| {
                let width = ui.available_width();
                let back = settings_icon_button(ui, "←", "Back to feed");
                ui.put(
                    egui::Rect::from_center_size(
                        egui::pos2(back.rect.left() + width / 2.0, back.rect.center().y),
                        Vec2::new(200.0, 32.0),
                    ),
                    egui::Label::new(RichText::new("Settings").size(22.0).strong()),
                );
                back.clicked()
            })
            .inner;
        if back {
            self.save_selection();
            self.settings_open = false;
            self.load_feed(ctx);
            return;
        }
        ui.add_space(12.0);
        egui::ScrollArea::vertical()
            .id_salt("settings_content")
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &self.error {
                    alert(ui, error, true);
                }
                if let Some(error) = &self.preference_error {
                    alert(ui, error, true);
                }
                if let Some(notice) = &self.notice {
                    alert(ui, notice, false);
                }
                let mut moved = None;
                let mut refresh = false;
                ui.columns(2, |columns| {
                    for (index, column) in columns.iter_mut().enumerate() {
                        let selected = index == 0;
                        column.horizontal_wrapped(|ui| {
                            ui.set_min_height(32.0);
                            ui.label(
                                RichText::new(if selected {
                                    "Selected channels · click to remove"
                                } else {
                                    "Available channels · click to add"
                                })
                                .strong(),
                            );
                            if !selected {
                                let label = if self.session.is_some() {
                                    "Refresh subscriptions"
                                } else {
                                    "Connect Google to import subscriptions"
                                };
                                refresh = ui
                                    .add_enabled_ui(!self.busy() && self.client.is_some(), |ui| {
                                        settings_icon_button(ui, "⟳", label)
                                    })
                                    .inner
                                    .clicked();
                            }
                        });
                        egui::ScrollArea::vertical()
                            .id_salt(("settings_channels", selected))
                            .max_height(240.0)
                            .min_scrolled_height(48.0)
                            .auto_shrink([false, false])
                            .show(column, |ui| {
                                for channel in self.subscriptions.iter().filter(|channel| {
                                    self.selected_channels.contains(&channel.channel_id) == selected
                                }) {
                                    if settings_channel_row(ui, channel, &mut self.images, selected)
                                        .clicked()
                                    {
                                        moved = Some((channel.channel_id.clone(), selected));
                                    }
                                }
                            });
                    }
                });
                if let Some((channel_id, selected)) = moved {
                    if selected {
                        self.selected_channels.remove(&channel_id);
                    } else {
                        self.selected_channels.insert(channel_id);
                    }
                    self.cancel_feed();
                    self.videos.clear();
                    self.retain_images();
                    self.save_selection();
                }
                if refresh {
                    if self.session.is_some() {
                        self.load_subscriptions(ctx);
                    } else {
                        self.login();
                    }
                }
                ui.add_sized(
                    [ui.available_width(), 22.0],
                    egui::Label::new(RichText::new("Theme").size(18.0).strong())
                        .halign(egui::Align::Min),
                );
                for row in Theme::ALL.chunks(5) {
                    ui.horizontal(|ui| {
                        for &theme in row {
                            if theme_swatch(ui, theme, self.preferences.theme == theme).clicked() {
                                self.set_theme(ctx, theme);
                            }
                        }
                    });
                }
                if self.selected_channels != self.settings_selection {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, "Apply selection") {
                            self.save_selection();
                            self.settings_open = false;
                            self.load_feed(ctx);
                        }
                    });
                }
            });
    }
}

fn settings_icon_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    let response = ui
        .add_sized(
            [32.0, 32.0],
            egui::Button::new(RichText::new(icon).size(22.0)).sense(if ui.is_enabled() {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            }),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response.on_hover_text(label)
}

fn settings_channel_row(
    ui: &mut egui::Ui,
    channel: &Subscription,
    images: &mut images::ImageCache,
    selected: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 48.0));
    let response = ui
        .interact(
            rect,
            egui::Id::new(("settings_channel", &channel.channel_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let label = format!(
        "Move {} to {} channels",
        channel.title,
        if selected { "available" } else { "selected" },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        ui.painter().rect(
            rect,
            6.0,
            visuals.weak_bg_fill,
            if response.has_focus() {
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color)
            } else {
                visuals.bg_stroke
            },
        );
        let avatar = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 24.0, rect.center().y),
            Vec2::splat(32.0),
        );
        if let Some(texture) = channel
            .thumbnail_url
            .as_deref()
            .and_then(|url| images.get(ui.ctx(), url))
        {
            egui::Image::new(&texture)
                .rounding(16.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter()
                .circle_filled(avatar.center(), 16.0, ui.visuals().selection.bg_fill);
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&channel.title),
                egui::FontId::proportional(13.0),
                ui.visuals().selection.stroke.color,
            );
        }
        let text = ui.painter().layout_job(card_text_job(
            &channel.title,
            (rect.width() - 56.0).max(0.0),
            1,
            15.0,
            ui.visuals().text_color(),
        ));
        ui.painter().galley(
            egui::pos2(rect.left() + 48.0, rect.center().y - text.size().y / 2.0),
            text,
            ui.visuals().text_color(),
        );
    }
    response.on_hover_text(label)
}

fn theme_swatch(ui: &mut egui::Ui, theme: Theme, selected: bool) -> egui::Response {
    let palette = theme.palette();
    let (_, rect) = ui.allocate_space(Vec2::splat(44.0));
    let response = ui
        .interact(rect, egui::Id::new(("theme", theme)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let label = format!("{} theme", palette.name);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            ui.is_enabled(),
            selected,
            &label,
        )
    });
    let center = rect.center();
    ui.painter().circle_filled(center, 16.0, palette.background);
    let half = (0..=24)
        .map(|step| center + Vec2::angled(step as f32 * std::f32::consts::PI / 24.0) * 16.0)
        .collect();
    ui.painter().add(egui::Shape::convex_polygon(
        half,
        palette.accent,
        Stroke::NONE,
    ));
    ui.painter().circle_stroke(
        center,
        16.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    if selected || response.hovered() {
        ui.painter().circle_stroke(
            center,
            19.0,
            Stroke::new(
                if selected { 2.0_f32 } else { 1.0_f32 },
                ui.visuals().hyperlink_color,
            ),
        );
    }
    let description = if selected {
        format!("{label} (selected)")
    } else {
        label
    };
    if response.has_focus() {
        ui.painter().circle_stroke(
            center,
            21.0,
            Stroke::new(1.0_f32, ui.visuals().text_color()),
        );
        response.show_tooltip_text(description);
        response
    } else {
        response.on_hover_text(description)
    }
}

fn configure_ui(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "IBM Plex Sans".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")),
    );
    fonts.font_data.insert(
        "Signika".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/Signika-Semibold.ttf")),
    );
    let proportional = fonts
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .unwrap();
    proportional.insert(0, "IBM Plex Sans".into());
    let mut header = proportional.clone();
    header.insert(0, "Signika".into());
    fonts
        .families
        .insert(egui::FontFamily::Name("Signika".into()), header);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| style.spacing.item_spacing = Vec2::new(10.0, 10.0));
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    let palette = theme.palette();
    ctx.set_theme(if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.window_rounding = egui::Rounding::same(14.0);
    visuals.panel_fill = palette.background;
    visuals.window_fill = if palette.dark {
        Color32::from_rgb(25, 25, 25)
    } else {
        Color32::WHITE
    };
    visuals.extreme_bg_color = palette.background;
    visuals.faint_bg_color = palette.background.lerp_to_gamma(palette.accent, 0.08);
    visuals.code_bg_color = palette.background;
    visuals.selection = egui::style::Selection {
        bg_fill: palette.accent,
        stroke: Stroke::new(
            1.0_f32,
            if palette.dark {
                Color32::BLACK
            } else {
                Color32::WHITE
            },
        ),
    };
    visuals.widgets.noninteractive.fg_stroke.color = if palette.dark {
        Color32::WHITE
    } else {
        // egui derives weak text by blending toward this fill.
        visuals.widgets.noninteractive.weak_bg_fill = Color32::from_gray(190);
        Color32::from_gray(32)
    };
    visuals.error_fg_color = if palette.dark {
        Color32::from_rgb(255, 120, 120)
    } else {
        Color32::from_rgb(176, 32, 48)
    };
    visuals.hyperlink_color = palette.accent;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    ctx.set_visuals(visuals);
}

fn profile_menu_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        ui.spacing_mut().button_padding.x = 12.0;
        let log_out = label == "Log out";
        let color = if log_out {
            ui.visuals().error_fg_color
        } else {
            ui.visuals().text_color()
        };
        let mut text = egui::text::LayoutJob::simple_singleline(
            label.into(),
            egui::TextStyle::Button.resolve(ui.style()),
            color,
        );
        // reserve icon space without changing the accessible button label.
        text.sections[0].leading_space = 24.0;
        let mut button = egui::Button::new(text).min_size(Vec2::new(ui.available_width(), 32.0));
        if !ui.is_enabled() {
            button = button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
        }
        let response = ui
            .add(button)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let center = egui::pos2(
            response.rect.left() + ui.spacing().button_padding.x + 8.0,
            response.rect.center().y,
        );
        let painter = ui.painter();
        let stroke = Stroke::new(1.5_f32, color);
        if log_out {
            painter.add(egui::Shape::line(
                vec![
                    center + Vec2::new(0.0, -7.0),
                    center + Vec2::new(-7.0, -7.0),
                    center + Vec2::new(-7.0, 7.0),
                    center + Vec2::new(0.0, 7.0),
                ],
                stroke,
            ));
            painter.line_segment(
                [center + Vec2::new(-3.0, 0.0), center + Vec2::new(8.0, 0.0)],
                stroke,
            );
            painter.add(egui::Shape::line(
                vec![
                    center + Vec2::new(4.0, -4.0),
                    center + Vec2::new(8.0, 0.0),
                    center + Vec2::new(4.0, 4.0),
                ],
                stroke,
            ));
        } else {
            painter.circle_stroke(center, 5.0, stroke);
            painter.circle_stroke(center, 2.0, stroke);
            for tooth in 0..8 {
                let direction = Vec2::angled(tooth as f32 * std::f32::consts::TAU / 8.0);
                painter.line_segment([center + direction * 5.0, center + direction * 8.0], stroke);
            }
        }
        response
    })
    .inner
}

fn centered(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(|ui| {
        content(ui);
    });
}

fn brand(ui: &mut egui::Ui) {
    ui.label(
        RichText::new("FEEDLESS")
            .size(16.0)
            .color(ui.visuals().hyperlink_color)
            .strong(),
    );
}

fn alert(ui: &mut egui::Ui, message: &str, error: bool) {
    let color = if error {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().hyperlink_color
    };
    ui.colored_label(color, message);
    ui.add_space(4.0);
}

fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    centered(ui, |ui| {
        ui.add_space(100.0);
        ui.label(RichText::new(title).size(24.0).strong());
        ui.label(RichText::new(body).weak());
    });
}

fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    let response = ui.add_sized(
        [220.0, 40.0],
        egui::Button::new(
            RichText::new(label)
                .strong()
                .color(ui.visuals().selection.stroke.color),
        )
        .fill(ui.visuals().selection.bg_fill),
    );
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.clicked()
}

fn secondary_button(ui: &mut egui::Ui, label: &str) -> bool {
    ui.button(label).clicked()
}

fn initials(name: &str) -> String {
    let value: String = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if value.is_empty() {
        "YT".into()
    } else {
        value
    }
}

fn feed_shortcuts_enabled(screen: Screen, settings_open: bool) -> bool {
    screen == Screen::Feed && !settings_open
}

fn validate_video_id(id: &str) -> Result<()> {
    if id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err(anyhow!("Invalid YouTube video ID"))
    }
}

fn grid_layout(available: f32) -> (usize, f32) {
    let columns = (((available + CARD_GAP) / (260.0 + CARD_GAP)).floor() as usize).clamp(1, 4);
    (
        columns,
        ((available - CARD_GAP * (columns - 1) as f32) / columns as f32).max(0.0),
    )
}

fn video_card_height(width: f32) -> f32 {
    width * 9.0 / 16.0 + 72.0
}

fn fit_player_rect(available: egui::Rect) -> egui::Rect {
    let width = available
        .width()
        .min(available.height() * 16.0 / 9.0)
        .max(0.0);
    egui::Rect::from_center_size(available.center(), Vec2::new(width, width * 9.0 / 16.0))
}

fn card_text_job(
    text: &str,
    width: f32,
    rows: usize,
    size: f32,
    color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size),
        color,
        width,
    );
    job.wrap.max_rows = rows;
    job.wrap.overflow_character = Some('…');
    job
}

fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn format_view_count(count: u64) -> String {
    if count < 1_000 {
        return format!("{count} views");
    }
    let units = [(1_000_u64, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    for (index, (divisor, suffix)) in units.iter().enumerate() {
        let tenths = (u128::from(count) * 10 + u128::from(*divisor) / 2) / u128::from(*divisor);
        if tenths >= 10_000 && index + 1 < units.len() {
            continue;
        }
        let whole = tenths / 10;
        let decimal = tenths % 10;
        return if decimal == 0 {
            format!("{whole}{suffix} views")
        } else {
            format!("{whole}.{decimal}{suffix} views")
        };
    }
    unreachable!()
}

fn creator_photo_url<'a>(video: &Video, subscriptions: &'a [Subscription]) -> Option<&'a str> {
    subscriptions
        .iter()
        .find(|channel| !video.channel_id.is_empty() && channel.channel_id == video.channel_id)
        .and_then(|channel| channel.thumbnail_url.as_deref())
}

fn video_thumbnail_url(video: &Video) -> Option<Cow<'_, str>> {
    let source = video.thumbnail_url.as_deref()?;
    let resolve = || {
        let mut url = Url::parse(source).ok()?;
        let host = url.host_str()?;
        if url.scheme() != "https"
            || !(host == "ytimg.com" || host.ends_with(".ytimg.com") || host == "img.youtube.com")
        {
            return None;
        }
        let parts: Vec<_> = url.path_segments()?.collect();
        let [kind @ ("vi" | "vi_webp"), id, file] = parts.as_slice() else {
            return None;
        };
        validate_video_id(id).ok()?;
        let (variant, extension) = file.rsplit_once('.')?;
        if !matches!(extension, "jpg" | "webp")
            || !matches!(
                variant,
                "default"
                    | "hqdefault"
                    | "sddefault"
                    | "0"
                    | "1"
                    | "2"
                    | "3"
                    | "hq1"
                    | "hq2"
                    | "hq3"
                    | "sd1"
                    | "sd2"
                    | "sd3"
            )
        {
            return None;
        }
        // youtube's legacy 4:3 variants can contain padding; mqdefault is widescreen.
        let path = format!("/{kind}/{id}/mqdefault.{extension}");
        url.set_path(&path);
        Some(url.into())
    };
    Some(match resolve() {
        Some(url) => Cow::Owned(url),
        None => Cow::Borrowed(source),
    })
}

fn relative_age(published_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - published_at).num_seconds().max(0);
    for (unit, length) in [
        ("year", 365 * 86_400),
        ("month", 30 * 86_400),
        ("week", 7 * 86_400),
        ("day", 86_400),
        ("hour", 3_600),
        ("minute", 60),
    ] {
        let count = seconds / length;
        if count > 0 {
            return format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
        }
    }
    "Just now".into()
}

fn video_details(video: &Video, now: DateTime<Utc>) -> String {
    let age = relative_age(video.published_at, now);
    match video.view_count {
        Some(views) => format!("{} · {age}", format_view_count(views)),
        None => age,
    }
}

fn video_card(
    ui: &mut egui::Ui,
    video: &Video,
    creator_photo: Option<&str>,
    images: &mut images::ImageCache,
    width: f32,
) -> bool {
    let image_height = width * 9.0 / 16.0;
    let (_, rect) = ui.allocate_space(Vec2::new(width, video_card_height(width)));
    let image_rect = egui::Rect::from_min_size(rect.min, Vec2::new(width, image_height));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("video", &video.video_id)),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &video.title)
    });
    #[cfg(test)]
    tests::record_card(video, &response, ui.clip_rect());
    let thumbnail_hovered = response.hovered() && ui.rect_contains_pointer(image_rect);
    if thumbnail_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let texture = video_thumbnail_url(video).and_then(|url| images.get(ui.ctx(), &url));
        ui.painter()
            .rect_filled(image_rect, 8.0, ui.visuals().faint_bg_color);
        if let Some(texture) = texture {
            let size = texture.size_vec2();
            let scale = (image_rect.width() / size.x).min(image_rect.height() / size.y);
            let fitted = egui::Rect::from_center_size(image_rect.center(), size * scale);
            egui::Image::new(&texture)
                .rounding(8.0)
                .paint_at(ui, fitted);
        } else {
            ui.painter().text(
                image_rect.center(),
                egui::Align2::CENTER_CENTER,
                "▶",
                egui::FontId::proportional(34.0),
                ui.visuals().hyperlink_color,
            );
        }
        if thumbnail_hovered || response.has_focus() {
            ui.painter().rect_stroke(
                image_rect,
                8.0,
                Stroke::new(2.0_f32, ui.visuals().hyperlink_color),
            );
        }
        if let Some(duration) = video.duration {
            let galley = ui.painter().layout_no_wrap(
                format_duration(duration),
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
            let badge = egui::Rect::from_min_size(
                image_rect.right_bottom() - Vec2::splat(6.0) - galley.size() - Vec2::new(8.0, 4.0),
                galley.size() + Vec2::new(8.0, 4.0),
            );
            ui.painter()
                .rect_filled(badge, 3.0, Color32::from_black_alpha(220));
            ui.painter()
                .galley(badge.min + Vec2::new(4.0, 2.0), galley, Color32::WHITE);
        }
        let avatar = egui::Rect::from_min_size(
            rect.min + Vec2::new(0.0, image_height + 8.0),
            Vec2::splat(36.0),
        );
        if let Some(texture) = creator_photo.and_then(|url| images.get(ui.ctx(), url)) {
            egui::Image::new(&texture)
                .rounding(18.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter()
                .circle_filled(avatar.center(), 18.0, ui.visuals().selection.bg_fill);
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&video.channel_title),
                egui::FontId::proportional(13.0),
                ui.visuals().selection.stroke.color,
            );
        }
        let text_width = (width - 48.0).max(0.0);
        let title = ui.painter().layout_job(card_text_job(
            &video.title,
            text_width,
            2,
            15.0,
            ui.visuals().text_color(),
        ));
        let title_pos = rect.min + Vec2::new(48.0, image_height + 8.0);
        let metadata_pos = title_pos + Vec2::new(0.0, title.size().y + 3.0);
        ui.painter()
            .galley(title_pos, title, ui.visuals().text_color());

        let color = ui.visuals().weak_text_color();
        let details = video_details(video, Utc::now());
        let suffix = ui.painter().layout_no_wrap(
            format!(" · {details}"),
            egui::FontId::proportional(12.0),
            color,
        );
        let channel_width = text_width - suffix.size().x;
        let ellipsis_width = ui
            .painter()
            .layout_no_wrap("…".into(), egui::FontId::proportional(12.0), color)
            .size()
            .x;
        let painter =
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(egui::Rect::from_min_max(
                    metadata_pos,
                    egui::pos2(rect.right(), rect.bottom()),
                )));
        if !video.channel_title.is_empty() && channel_width >= ellipsis_width {
            let channel = painter.layout_job(card_text_job(
                &video.channel_title,
                channel_width,
                1,
                12.0,
                color,
            ));
            let suffix_pos = metadata_pos + Vec2::new(channel.size().x, 0.0);
            painter.galley(metadata_pos, channel, color);
            painter.galley(suffix_pos, suffix, color);
        } else {
            let details = painter.layout_job(card_text_job(&details, text_width, 1, 12.0, color));
            painter.galley(metadata_pos, details, color);
        }
    }
    response.clicked()
}

fn parse_client(input: &str) -> Result<OAuthClient> {
    #[derive(Deserialize)]
    struct File {
        installed: Option<Installed>,
        web: Option<Installed>,
    }
    #[derive(Deserialize)]
    struct Installed {
        client_id: String,
        client_secret: String,
    }
    let file: File = serde_json::from_str(input).context("OAuth client JSON is not valid JSON")?;
    let value = file
        .installed
        .or(file.web)
        .ok_or_else(|| anyhow!("JSON must contain an installed or web client"))?;
    if value.client_id.contains("YOUR_CLIENT") || value.client_secret.contains("YOUR_CLIENT") {
        return Err(anyhow!(
            "Replace the placeholder client id and secret in the OAuth client JSON"
        ));
    }
    if value.client_id.trim().is_empty() || value.client_secret.trim().is_empty() {
        return Err(anyhow!("OAuth client id and secret are required"));
    }
    Ok(OAuthClient {
        client_id: value.client_id,
        client_secret: value.client_secret,
    })
}

fn load_client(path: &Path) -> Result<OAuthClient> {
    let input = fs::read_to_string(path)
        .with_context(|| format!("Could not read OAuth client at {}", path.display()))?;
    parse_client(&input)
        .with_context(|| format!("Could not parse OAuth client at {}", path.display()))
}

fn state_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "Feedless", "FeedlessYt")
        .map(|dirs| dirs.data_local_dir().join("state.json"))
}

fn load_state(path: &Option<PathBuf>) -> Result<LocalState> {
    let Some(path) = path else {
        return Ok(LocalState::default());
    };
    if !path.exists() {
        return Ok(LocalState::default());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn preferences_path(state_path: &Option<PathBuf>) -> Option<PathBuf> {
    state_path
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| path.with_file_name("preferences.json"))
}

fn load_preferences(state_path: &Option<PathBuf>) -> Result<Preferences> {
    let Some(path) = preferences_path(state_path) else {
        return Ok(Preferences::default());
    };
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(error.into()),
    }
}

fn save_json(path: &Path, state: &impl Serialize) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(anyhow!("app data directory is unavailable"));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(state)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn credential_entry() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER)?)
}

fn load_credentials() -> Result<Option<Credentials>> {
    match credential_entry()?.get_password() {
        Ok(value) => Ok(Some(serde_json::from_str(&value)?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(anyhow!(error.to_string())),
    }
}

fn save_credentials(credentials: &Credentials) -> Result<()> {
    credential_entry()?.set_password(&serde_json::to_string(credentials)?)?;
    Ok(())
}

fn delete_credentials() -> Result<()> {
    match credential_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(anyhow!(error.to_string())),
    }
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
            |token| {
                Client::builder()
                    .timeout(Duration::from_secs(15))
                    .build()?
                    .post("https://oauth2.googleapis.com/revoke")
                    .form(&[("token", token)])
                    .send()?
                    .error_for_status()?;
                Ok(())
            },
            || Ok(clear_saved_feed(&state_path)?),
            delete_credentials,
        );
        let _ = tx.send(Event::LoggedOut(outcome));
    });
}

fn clear_saved_feed(path: &Path) -> std::io::Result<()> {
    if !path.as_os_str().is_empty() {
        remove_if_exists(path)?;
        remove_if_exists(&path.with_extension("tmp"))?;
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn login_flow(client_config: &OAuthClient) -> Result<(Session, String)> {
    let listener =
        TcpListener::bind("127.0.0.1:0").context("could not open a local OAuth callback")?;
    let port = listener.local_addr()?.port();
    let state: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    let verifier: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth2callback");
    let mut auth = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    auth.query_pairs_mut()
        .append_pair("client_id", &client_config.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    webbrowser::open(auth.as_str()).context("could not open the system browser")?;
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let callback = loop {
        if Instant::now() >= deadline {
            return Err(anyhow!("Google sign-in timed out"));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                let request = match read_callback(&mut stream) {
                    Ok(request) => request,
                    Err(_) => continue,
                };
                let parsed = match parse_callback(&request) {
                    Ok(callback) => callback,
                    Err(_) => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                };
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nYou can return to Feedless.",
                );
                break parsed;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error.into()),
        }
    };
    if callback.state.as_deref() != Some(state.as_str()) {
        return Err(anyhow!("Google sign-in state did not match"));
    }
    let code = callback.code.ok_or_else(|| {
        anyhow!(callback
            .error
            .unwrap_or_else(|| "Google sign-in was cancelled".into()))
    })?;
    let token = Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_config.client_id.as_str()),
            ("client_secret", client_config.client_secret.as_str()),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .send()?
        .error_for_status()?
        .json::<TokenResponse>()?;
    let access_token = token.access_token;
    let session = Session::new(token.refresh_token.unwrap_or_default());
    *session
        .access_token
        .lock()
        .map_err(|_| anyhow!("OAuth token cache is unavailable"))? = Some((
        access_token.clone(),
        Instant::now() + Duration::from_secs(token.expires_in.unwrap_or(3600)),
    ));
    Ok((session, access_token))
}

fn read_callback(stream: &mut TcpStream) -> Result<String> {
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    while bytes.len() < 8192 {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n")
            || bytes.windows(2).any(|window| window == b"\n\n")
        {
            break;
        }
    }
    if bytes.len() >= 8192 {
        return Err(anyhow!("OAuth callback request was too large"));
    }
    let request = String::from_utf8(bytes).context("OAuth callback was not UTF-8")?;
    request
        .lines()
        .next()
        .ok_or_else(|| anyhow!("OAuth callback was empty"))
        .map(str::to_owned)
}

struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

fn parse_callback(request: &str) -> Result<Callback> {
    let mut parts = request.split_whitespace();
    if parts.next() != Some("GET") {
        return Err(anyhow!("OAuth callback method was not GET"));
    }
    let path = parts
        .next()
        .ok_or_else(|| anyhow!("OAuth callback request was malformed"))?;
    let url = Url::parse(&format!("http://localhost{path}"))?;
    if url.path() != "/oauth2callback" {
        return Err(anyhow!("unexpected OAuth callback path"));
    }
    let mut params = HashMap::new();
    for (key, value) in url.query_pairs() {
        if !matches!(key.as_ref(), "state" | "code" | "error") {
            continue;
        }
        if params
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(anyhow!("OAuth callback contains duplicate parameters"));
        }
    }
    Ok(Callback {
        state: params.remove("state"),
        code: params.remove("code"),
        error: params.remove("error"),
    })
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
}

fn refresh_access_token(
    client: &Client,
    client_config: &OAuthClient,
    refresh_token: &str,
) -> Result<TokenResponse> {
    let token = client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_config.client_id.as_str()),
            ("client_secret", client_config.client_secret.as_str()),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .send()?
        .error_for_status()?
        .json::<TokenResponse>()?;
    Ok(token)
}

fn session_access(
    client: &Client,
    client_config: &OAuthClient,
    session: &Session,
) -> Result<String> {
    let mut cached = session
        .access_token
        .lock()
        .map_err(|_| anyhow!("OAuth token cache is unavailable"))?;
    if let Some((token, expires_at)) = cached.as_ref() {
        if expires_at.saturating_duration_since(Instant::now()) > Duration::from_secs(60) {
            return Ok(token.clone());
        }
    }
    let token = refresh_access_token(client, client_config, &session.refresh_token)?;
    let expires_at = Instant::now() + Duration::from_secs(token.expires_in.unwrap_or(3600));
    let access_token = token.access_token;
    *cached = Some((access_token.clone(), expires_at));
    Ok(access_token)
}

fn auth_get(
    client: &Client,
    access_token: &str,
    endpoint: &str,
    params: &[(&str, String)],
) -> Result<serde_json::Value> {
    Ok(client
        .get(endpoint)
        .bearer_auth(access_token)
        .query(params)
        .send()?
        .error_for_status()?
        .json()?)
}

fn fetch_profile(client: &Client, access_token: &str) -> Result<Profile> {
    let data = auth_get(
        client,
        access_token,
        "https://www.googleapis.com/youtube/v3/channels",
        &[("part", "snippet".into()), ("mine", "true".into())],
    )?;
    Ok(profile_from_response(&data))
}

fn profile_from_response(data: &serde_json::Value) -> Profile {
    let snippet = &data["items"][0]["snippet"];
    Profile {
        name: snippet["title"].as_str().unwrap_or("YouTube").to_owned(),
        photo_url: snippet["thumbnails"]["default"]["url"]
            .as_str()
            .map(str::to_owned),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionsPage {
    #[serde(default, deserialize_with = "subscription_items")]
    items: Option<Vec<SubscriptionItem>>,
    page_info: Option<SubscriptionPageInfo>,
    next_page_token: Option<String>,
}

fn subscription_items<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Vec<SubscriptionItem>>, D::Error> {
    Vec::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionPageInfo {
    total_results: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionResource {
    channel_id: Option<String>,
}

#[derive(Deserialize)]
struct SubscriptionThumbnail {
    url: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionSnippet {
    resource_id: Option<SubscriptionResource>,
    title: Option<String>,
    description: Option<String>,
    #[serde(default)]
    thumbnails: HashMap<String, SubscriptionThumbnail>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionItem {
    #[serde(default)]
    snippet: SubscriptionSnippet,
    content_details: Option<SubscriptionResource>,
}

fn subscription_object(
    value: &serde_json::Value,
) -> Result<&serde_json::Map<String, serde_json::Value>> {
    value
        .as_object()
        .ok_or_else(|| anyhow!("expected an object in subscriptions response"))
}

fn parse_subscriptions_page(value: serde_json::Value) -> Result<SubscriptionsPage> {
    // serde also accepts positional arrays for structs; require subscription objects.
    let data = subscription_object(&value)?;
    if let Some(info) = data.get("pageInfo").filter(|info| !info.is_null()) {
        subscription_object(info)?;
    }
    if let Some(items) = data.get("items").and_then(serde_json::Value::as_array) {
        for item in items {
            let item = subscription_object(item)?;
            if let Some(details) = item
                .get("contentDetails")
                .filter(|details| !details.is_null())
            {
                subscription_object(details)?;
            }
            if let Some(snippet) = item.get("snippet") {
                let snippet = subscription_object(snippet)?;
                if let Some(resource) = snippet
                    .get("resourceId")
                    .filter(|resource| !resource.is_null())
                {
                    subscription_object(resource)?;
                }
                if let Some(thumbnails) = snippet.get("thumbnails") {
                    for thumbnail in subscription_object(thumbnails)?.values() {
                        subscription_object(thumbnail)?;
                    }
                }
            }
        }
    }
    serde_json::from_value(value).context("invalid subscriptions response")
}

fn fetch_subscriptions(client: &Client, access_token: &str) -> Result<Vec<Subscription>> {
    fetch_subscriptions_with(|params| {
        auth_get(
            client,
            access_token,
            "https://www.googleapis.com/youtube/v3/subscriptions",
            params,
        )
    })
}

fn fetch_subscriptions_with(
    mut fetch: impl FnMut(&[(&str, String)]) -> Result<serde_json::Value>,
) -> Result<Vec<Subscription>> {
    let mut result = Vec::new();
    let mut page: Option<String> = None;
    let mut seen = HashSet::new();
    loop {
        let mut params = vec![
            ("part", "snippet,contentDetails".into()),
            ("mine", "true".into()),
            ("maxResults", "50".into()),
            (
                "fields",
                "nextPageToken,pageInfo(totalResults),items".into(),
            ),
        ];
        if let Some(token) = &page {
            params.push(("pageToken", token.clone()));
        }
        let data = parse_subscriptions_page(fetch(&params)?)?;
        let items = match data.items {
            Some(items) => items,
            None if data.page_info.and_then(|info| info.total_results) == Some(0)
                && data.next_page_token.is_none() =>
            {
                Vec::new()
            }
            None => return Err(anyhow!("subscriptions response is missing items")),
        };
        for item in items {
            let resource = item.snippet.resource_id.and_then(|id| id.channel_id);
            let content = item.content_details.and_then(|id| id.channel_id);
            if resource
                .iter()
                .chain(content.iter())
                .any(|id| !rss::valid_channel_id(id))
            {
                return Err(anyhow!("subscription has an invalid channel ID"));
            }
            let channel_id = resource
                .or(content)
                .ok_or_else(|| anyhow!("subscription is missing a channel ID"))?;
            result.push(Subscription {
                channel_id,
                title: item
                    .snippet
                    .title
                    .unwrap_or_else(|| "Untitled channel".into()),
                description: item.snippet.description.unwrap_or_default(),
                thumbnail_url: item
                    .snippet
                    .thumbnails
                    .get("default")
                    .and_then(|image| image.url.clone()),
            });
        }
        let Some(next) = data.next_page_token else {
            break;
        };
        if next.trim().is_empty() || !seen.insert(next.clone()) {
            return Err(anyhow!("invalid or repeated subscriptions page token"));
        }
        page = Some(next);
    }
    Ok(result)
}

fn fetch_video_metadata(
    client: &Client,
    access_token: &str,
    videos: &[Video],
    cancelled: &AtomicBool,
) -> Result<Vec<VideoMetadata>> {
    fetch_video_metadata_with(videos, cancelled, |params| {
        auth_get(
            client,
            access_token,
            "https://www.googleapis.com/youtube/v3/videos",
            params,
        )
    })
}

fn fetch_video_metadata_with(
    videos: &[Video],
    cancelled: &AtomicBool,
    mut request: impl FnMut(&[(&str, String)]) -> Result<serde_json::Value>,
) -> Result<Vec<VideoMetadata>> {
    let mut result = Vec::new();
    for batch in videos.chunks(50) {
        if cancelled.load(Ordering::Relaxed) {
            return Err(anyhow!("metadata operation cancelled"));
        }
        let data = request(&[
            ("part", "contentDetails,statistics".into()),
            (
                "id",
                batch
                    .iter()
                    .map(|video| video.video_id.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            ("maxResults", "50".into()),
        ])?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(anyhow!("metadata operation cancelled"));
        }
        if let Some(items) = data["items"].as_array() {
            for item in items {
                let Some(video_id) = item["id"].as_str() else {
                    continue;
                };
                result.push(VideoMetadata {
                    video_id: video_id.to_owned(),
                    duration: item["contentDetails"]["duration"]
                        .as_str()
                        .and_then(parse_iso_duration),
                    view_count: item["statistics"]["viewCount"]
                        .as_str()
                        .and_then(|value| value.parse().ok()),
                });
            }
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(anyhow!("metadata operation cancelled"));
    }
    Ok(result)
}

fn parse_iso_duration(value: &str) -> Option<u64> {
    let input = value.strip_prefix('P')?;
    let (date, time) = input.split_once('T').unwrap_or((input, ""));
    let mut total = 0_u64;
    for (part, units) in [
        (date, [('D', 86_400_u64), (' ', 0), (' ', 0)]),
        (time, [('H', 3_600_u64), ('M', 60), ('S', 1)]),
    ] {
        let mut number = String::new();
        for character in part.chars() {
            if character.is_ascii_digit() {
                number.push(character);
            } else {
                let multiplier = units.iter().find(|(unit, _)| *unit == character)?.1;
                let amount: u64 = number.parse().ok()?;
                total = total.checked_add(amount.checked_mul(multiplier)?)?;
                number.clear();
            }
        }
        if !number.is_empty() {
            return None;
        }
    }
    Some(total)
}

fn same_selection(current: &HashSet<String>, requested: &[String]) -> bool {
    current.len() == requested.len() && requested.iter().all(|id| current.contains(id))
}

fn merge_video_metadata(videos: &mut [Video], metadata: Vec<VideoMetadata>) {
    let metadata: HashMap<_, _> = metadata
        .into_iter()
        .map(|item| (item.video_id.clone(), item))
        .collect();
    for video in videos {
        if let Some(item) = metadata.get(&video.video_id) {
            video.duration = item.duration;
            video.view_count = item.view_count;
        }
    }
}

fn sort_videos(items: &mut [Video]) {
    items.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| a.video_id.cmp(&b.video_id))
    });
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 560.0 + HEADER_HEIGHT])
            .with_title("Feedless")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("bundled window icon"),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "Feedless",
        options,
        Box::new(|cc| Ok(Box::new(FeedlessApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIOLET: Color32 = Color32::from_rgb(180, 78, 255);

    fn apply_theme(ctx: &egui::Context) {
        configure_ui(ctx);
        super::apply_theme(ctx, Theme::default());
    }

    struct CardRecord {
        video_id: String,
        id: egui::Id,
        rect: egui::Rect,
        visible: bool,
        clicked: bool,
    }

    #[derive(Default)]
    struct FeedFrame {
        cards: Vec<CardRecord>,
        rows: std::ops::Range<usize>,
        columns: usize,
        width: f32,
        grid_id: Option<egui::Id>,
        scroll: Option<(egui::Id, f32, Vec2, egui::Rect)>,
    }

    thread_local! {
        static FEED_FRAME: std::cell::RefCell<Option<FeedFrame>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn record_card(video: &Video, response: &egui::Response, clip: egui::Rect) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.cards.push(CardRecord {
                    video_id: video.video_id.clone(),
                    id: response.id,
                    rect: response.rect,
                    visible: clip.intersects(response.rect),
                    clicked: response.clicked(),
                });
            }
        });
    }

    pub(super) fn record_rows(
        ui: &egui::Ui,
        rows: std::ops::Range<usize>,
        columns: usize,
        width: f32,
    ) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.rows = rows;
                frame.columns = columns;
                frame.width = width;
                frame.grid_id = Some(ui.make_persistent_id("video_grid"));
            }
        });
    }

    pub(super) fn record_scroll(scroll: &egui::scroll_area::ScrollAreaOutput<()>) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.scroll = Some((
                    scroll.id,
                    scroll.state.offset.y,
                    scroll.content_size,
                    scroll.inner_rect,
                ));
            }
        });
    }

    fn scrolling_app(count: usize) -> FeedlessApp {
        FeedlessApp {
            screen: Screen::Feed,
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: (0..count)
                .map(|index| {
                    let mut video = synthetic_video(&format!("video {index}"));
                    // deliberately invalid IDs keep click tests away from every playback backend.
                    video.video_id = format!("test-{index}");
                    video
                })
                .collect(),
            ..Default::default()
        }
    }

    fn feed_frame(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        offset: Option<f32>,
        events: Vec<egui::Event>,
    ) -> FeedFrame {
        let mut constructions = 0;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                app.header(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(offset) = offset {
                        let id = ui.make_persistent_id(egui::Id::new("scroll_area"));
                        let mut state = egui::scroll_area::State::load(ctx, id).unwrap_or_default();
                        state.offset.y = offset;
                        state.store(ctx, id);
                    }
                    let spacing = ui.spacing().item_spacing;
                    app.feed_view(ui, ctx);
                    assert_eq!(ui.spacing().item_spacing, spacing);
                });
                FEED_FRAME.with_borrow(|frame| {
                    constructions += frame.as_ref().unwrap().cards.len();
                });
            },
        );
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        // include discarded sizing passes in the construction budget.
        let visible_rows = (size.y / (video_card_height(frame.width) + CARD_GAP)).ceil() as usize;
        assert!(constructions <= (visible_rows + 2) * frame.columns * 2);
        frame
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.1, "{actual} != {expected}");
    }

    #[test]
    fn virtual_feed_geometry_and_actual_card_constructions() {
        for count in [2, 3, 100, 1000, 101] {
            for (columns, screen_width) in [(1, 300.0), (2, 600.0), (3, 900.0), (4, 1200.0)] {
                let size = Vec2::new(screen_width, 760.0);
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                let mut app = scrolling_app(count);
                let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
                let (_, _, extent, viewport) = top.scroll.unwrap();
                assert_eq!(top.columns, columns);
                let pitch = video_card_height(top.width) + CARD_GAP;
                let max_offset = (extent.y - viewport.height()).max(0.0);
                // include row transitions: the inset must not hide an intersecting previous card.
                assert!(CARD_GAP - 12.0 > ctx.style().visuals.clip_rect_margin);
                for offset in [
                    0.0,
                    pitch - 0.5,
                    pitch,
                    pitch + 0.5,
                    max_offset / 2.0,
                    max_offset,
                ] {
                    let offset = offset.min(max_offset);
                    let frame = feed_frame(&ctx, &mut app, size, Some(offset), vec![]);
                    let (scroll_id, actual_offset, extent, viewport) = frame.scroll.unwrap();
                    assert_eq!(scroll_id, top.scroll.unwrap().0);
                    assert_eq!(frame.grid_id, top.grid_id);
                    assert_near(actual_offset, offset);
                    let used_columns = columns.min(count);
                    assert_near(
                        extent.x,
                        used_columns as f32 * frame.width + CARD_GAP * (used_columns - 1) as f32,
                    );
                    assert_near(
                        viewport.width(),
                        columns as f32 * frame.width + CARD_GAP * (columns - 1) as f32,
                    );
                    assert_near(
                        extent.y,
                        12.0 + count.div_ceil(columns) as f32 * pitch - CARD_GAP,
                    );
                    let first = (offset / pitch).floor() as usize;
                    let last = ((offset + viewport.height()) / pitch).ceil() as usize + 1;
                    let rows = count.div_ceil(columns);
                    let first = if last > rows {
                        rows.saturating_sub(last - first)
                    } else {
                        first
                    };
                    let last = last.min(rows);
                    assert_eq!(frame.rows, first..last);
                    assert_eq!(
                        frame.cards.len(),
                        (last * columns).min(count) - first * columns
                    );
                    assert!(
                        frame.cards.len() < 24,
                        "constructed {} of {count}",
                        frame.cards.len()
                    );
                    let clip = viewport.expand(ctx.style().visuals.clip_rect_margin);
                    for index in 0..count {
                        let rect = egui::Rect::from_min_size(
                            viewport.min
                                + Vec2::new(
                                    (index % columns) as f32 * (frame.width + CARD_GAP),
                                    12.0 + (index / columns) as f32 * pitch - offset,
                                ),
                            Vec2::new(frame.width, video_card_height(frame.width)),
                        );
                        let constructed = (first * columns..last * columns).contains(&index);
                        assert!(
                            !clip.intersects(rect) || constructed,
                            "visible card {index} skipped"
                        );
                        if constructed {
                            let card = &frame.cards[index - first * columns];
                            assert_eq!(card.video_id, format!("test-{index}"));
                            assert_near(card.rect.min.distance(rect.min), 0.0);
                            assert_near(card.rect.max.distance(rect.max), 0.0);
                        }
                    }
                    if offset == max_offset {
                        assert_eq!(
                            frame.cards.last().unwrap().video_id,
                            format!("test-{}", count - 1)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn virtual_feed_clamps_after_resize_and_shrink_without_a_blank_frame() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let narrow = Vec2::new(300.0, 760.0);
        let top = feed_frame(&ctx, &mut app, narrow, Some(0.0), vec![]);
        let (_, _, extent, viewport) = top.scroll.unwrap();
        let bottom = extent.y - viewport.height();
        feed_frame(&ctx, &mut app, narrow, Some(bottom), vec![]);
        for (size, count) in [
            (Vec2::new(1200.0, 760.0), 1000),
            (Vec2::new(1200.0, 760.0), 7),
            (narrow, 1),
        ] {
            app.videos.truncate(count);
            let frame = feed_frame(&ctx, &mut app, size, None, vec![]);
            let (_, offset, extent, viewport) = frame.scroll.unwrap();
            assert_near(offset, (extent.y - viewport.height()).max(0.0));
            assert!(frame.cards.iter().any(|card| card.visible));
            let pitch = video_card_height(frame.width) + CARD_GAP;
            for (index, card) in frame.cards.iter().enumerate() {
                assert_near(
                    card.rect.top(),
                    viewport.top()
                        + 12.0
                        + (frame.rows.start + index / frame.columns) as f32 * pitch
                        - offset,
                );
            }
            assert_eq!(
                frame.cards.last().unwrap().video_id,
                format!("test-{}", count - 1)
            );
            let next = feed_frame(&ctx, &mut app, size, None, vec![]);
            assert_near(next.scroll.unwrap().1, offset);
        }
    }

    #[test]
    fn virtual_feed_preserves_video_ids_and_scrolled_click_target() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let size = Vec2::new(900.0, 760.0);
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let middle = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
        let target = middle
            .cards
            .iter()
            .find(|card| card.visible && card.rect.top() > middle.scroll.unwrap().3.top())
            .unwrap();
        let moved = feed_frame(&ctx, &mut app, size, Some(3270.0), vec![]);
        assert_near(moved.scroll.unwrap().1, 3270.0);
        assert_ne!(middle.rows.start, moved.rows.start);
        let same = moved
            .cards
            .iter()
            .find(|card| card.video_id == target.video_id)
            .unwrap();
        assert_eq!(same.id, target.id);
        assert_eq!(middle.grid_id, moved.grid_id);
        let pos = same.rect.center();
        let mut clicked = None;
        for pressed in [true, false] {
            let frame = feed_frame(
                &ctx,
                &mut app,
                size,
                None,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if !pressed {
                clicked = frame.cards.into_iter().find(|card| card.clicked);
            }
        }
        let clicked = clicked.expect("scrolled card received the click");
        assert_eq!(clicked.video_id, target.video_id);
        assert_eq!(clicked.id, target.id);
        assert!(app
            .error
            .as_deref()
            .unwrap()
            .contains("Invalid YouTube video ID"));
        assert!(app.playing.is_none());
        assert_eq!(app.videos.len(), 1000);

        app.videos.rotate_left(3);
        let reordered = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
        let resized = feed_frame(
            &ctx,
            &mut app,
            Vec2::new(1200.0, 760.0),
            Some(2300.0),
            vec![],
        );
        for frame in [&reordered, &resized] {
            let same = frame
                .cards
                .iter()
                .find(|card| card.video_id == target.video_id)
                .unwrap();
            assert_eq!(same.id, target.id);
            assert_eq!(frame.grid_id, middle.grid_id);
        }
    }

    #[test]
    fn virtual_feed_responds_to_wheel_input_over_the_cards() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let size = Vec2::new(900.0, 760.0);
        let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let pos = top.scroll.unwrap().3.center();
        let scrolled = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -300.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(scrolled.scroll.unwrap().1 > 0.0);
        let next = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert!(next.cards.iter().any(|card| card.visible));
        assert!(next.cards[0].rect.top() < top.cards[0].rect.top());
    }

    #[test]
    fn subscription_import_drains_refresh_once_using_the_latest_selection() {
        for success in [false, true] {
            for empty in [false, true] {
                let ctx = egui::Context::default();
                let path = synthetic_path("pending-feed");
                let (tx, rx) = mpsc::channel();
                let old_owner = FeedOwnerHandle::new();
                let old_cancelled = old_owner.cancellation();
                let mut app = FeedlessApp {
                    active_job: Some(ActiveJob::Subscriptions),
                    event_rx: Some(rx),
                    feed_owner: Some(old_owner),
                    selected_channels: HashSet::from(["invalid/old".into()]),
                    videos: vec![synthetic_video("old feed")],
                    state_path: Some(path.clone()),
                    ..Default::default()
                };
                app.load_feed(&ctx);
                app.selected_channels = if empty {
                    HashSet::new()
                } else {
                    HashSet::from(["invalid/latest".into()])
                };
                app.cancel_feed();
                assert!(old_cancelled.load(Ordering::Relaxed));
                assert_eq!(app.active_job, Some(ActiveJob::Subscriptions));
                app.load_feed(&ctx);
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
                    assert!(!app.notice.as_deref().unwrap().contains("revoked"));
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
        assert!(app.settings_selection.is_empty());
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
    fn subscriptions_accept_only_explicit_empty_responses() {
        for value in [
            serde_json::json!({"items": []}),
            serde_json::json!({"pageInfo": {"totalResults": 0}}),
        ] {
            assert!(fetch_subscriptions_with(|_| Ok(value.clone()))
                .unwrap()
                .is_empty());
        }
        for value in [
            serde_json::json!({}),
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!([[], null, null]),
            serde_json::json!({"items": null}),
            serde_json::json!({"items": {}}),
            serde_json::json!({"items": "wrong"}),
            serde_json::json!({"pageInfo": {"totalResults": 1}}),
            serde_json::json!({"pageInfo": {"totalResults": "0"}}),
            serde_json::json!({"pageInfo": [0]}),
            serde_json::json!({"pageInfo": {"totalResults": 0}, "nextPageToken": "next"}),
            serde_json::json!({"items": [], "nextPageToken": 7}),
        ] {
            assert!(
                fetch_subscriptions_with(|_| Ok(value.clone())).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn subscriptions_validate_item_shapes_ids_and_display_defaults() {
        for item in [
            serde_json::Value::Null,
            serde_json::json!("wrong"),
            serde_json::json!([{"resourceId": {"channelId": "id"}}, null]),
            serde_json::json!({}),
            serde_json::json!({"snippet": null}),
            serde_json::json!({"snippet": {"resourceId": {"channelId": 7}}}),
            serde_json::json!({"snippet": {"resourceId": {"channelId": ""}}}),
            serde_json::json!({"snippet": {"resourceId": ["id"]}}),
            serde_json::json!({"contentDetails": ["id"]}),
            serde_json::json!({"snippet": [{"channelId": "id"}, null, null, {}]}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"thumbnails": {"default": ["url"]}}}),
            serde_json::json!({"contentDetails": {"channelId": " \t\n"}}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"title": []}}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"thumbnails": []}}),
        ] {
            assert!(
                fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [item]}))).is_err(),
                "accepted {item}"
            );
        }
        for id in [
            "", " \t\n", "bad id", " id", "id ", "bad/id", "café", "频道",
        ] {
            for item in [
                serde_json::json!({"snippet": {"resourceId": {"channelId": id}}, "contentDetails": {"channelId": "valid"}}),
                serde_json::json!({"snippet": {"resourceId": {"channelId": "valid"}}, "contentDetails": {"channelId": id}}),
            ] {
                assert!(
                    fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [item]}))).is_err(),
                    "accepted {item}"
                );
            }
        }
        for id in ["a", "Z9", "-", "_", "aB0-_"] {
            let items = fetch_subscriptions_with(|_| {
                Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": id}}]}))
            })
            .unwrap();
            assert_eq!(items[0].channel_id, id);
        }
        let items = fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [
            {"contentDetails": {"channelId": "short"}},
            {"snippet": {"resourceId": {"channelId": "primary"}, "title": "Channel", "description": "Description", "thumbnails": {"default": {"url": "default"}, "high": {"url": "high"}}}, "contentDetails": {"channelId": "fallback"}}
        ]}))).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].channel_id, "short");
        assert_eq!(items[0].title, "Untitled channel");
        assert!(items[0].description.is_empty());
        assert!(items[0].thumbnail_url.is_none());
        assert_eq!(items[1].channel_id, "primary");
        assert_eq!(items[1].title, "Channel");
        assert_eq!(items[1].description, "Description");
        assert_eq!(items[1].thumbnail_url.as_deref(), Some("default"));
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
        app.settings_selection = HashSet::from(["channel-1".into()]);
        app.videos.push(synthetic_video("cached"));
        app.state_path = Some(path.clone());
        app.persist_cache();
        assert!(app.error.is_none());
        let state = serde_json::to_value(app.local_state()).unwrap();
        let settings = app.settings_selection.clone();
        let saved = fs::read(&path).unwrap();
        app.active_job = Some(ActiveJob::Subscriptions);
        app.event_rx = Some(rx);
        assert!(!app.pending_feed_refresh);
        tx.send(Event::Subscriptions(Err(error.clone()))).unwrap();
        app.poll_events(&egui::Context::default());
        assert_eq!(serde_json::to_value(app.local_state()).unwrap(), state);
        assert_eq!(app.settings_selection, settings);
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(app.error.as_deref(), Some(error.as_str()));
        assert!(!app.busy());
        assert!(!app.pending_feed_refresh);
        assert!(app.feed_owner.is_none());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn subscriptions_paginate_and_reject_later_errors_and_token_cycles() {
        let mut calls = 0;
        let items = fetch_subscriptions_with(|params| {
            assert!(params.iter().any(|(key, value)| *key == "fields" && value.contains("pageInfo(totalResults)")));
            let token = params.iter().find(|(key, _)| *key == "pageToken").map(|(_, value)| value.as_str());
            calls += 1;
            match calls {
                1 => { assert_eq!(token, None); Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "a"}}], "nextPageToken": "second"})) }
                2 => { assert_eq!(token, Some("second")); Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "b"}}]})) }
                _ => panic!("extra page"),
            }
        }).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(
            items
                .iter()
                .map(|item| item.channel_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        for malformed in [false, true] {
            let mut calls = 0;
            let result = fetch_subscriptions_with(|_| {
                calls += 1;
                if calls == 1 {
                    Ok(
                        serde_json::json!({"items": [{"contentDetails": {"channelId": "a"}}], "nextPageToken": "second"}),
                    )
                } else if malformed {
                    Ok(serde_json::json!({"items": [{}]}))
                } else {
                    Err(anyhow!("later page failed"))
                }
            });
            assert!(result.is_err());
            assert_eq!(calls, 2);
        }
        for tokens in [vec!["a", "a"], vec!["a", "b", "a"], vec![""]] {
            let mut calls = 0;
            let result = fetch_subscriptions_with(|_| {
                let token = tokens.get(calls).expect("cycle must stop requests");
                calls += 1;
                Ok(serde_json::json!({"items": [], "nextPageToken": token}))
            });
            assert!(result.is_err());
            assert_eq!(calls, tokens.len());
        }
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

    #[test]
    fn oauth_access_token_is_reused_until_near_expiry() {
        let session = Session::new("refresh".into());
        *session.access_token.lock().unwrap() = Some((
            "cached-access".into(),
            Instant::now() + Duration::from_secs(600),
        ));
        let client = Client::builder().build().unwrap();
        let config = OAuthClient {
            client_id: "unused-client".into(),
            client_secret: "unused-secret".into(),
        };
        assert_eq!(
            session_access(&client, &config, &session).unwrap(),
            "cached-access"
        );
    }

    #[test]
    fn video_metadata_duration_and_view_counts_are_formatted() {
        assert_eq!(parse_iso_duration("PT2M3S"), Some(123));
        assert_eq!(parse_iso_duration("P1DT2H3M4S"), Some(93_784));
        assert_eq!(parse_iso_duration("not-a-duration"), None);
        assert_eq!(format_duration(3_723), "1:02:03");
        assert_eq!(format_duration(123), "2:03");
        for (count, expected) in [
            (0, "0 views"),
            (999, "999 views"),
            (1_000, "1K views"),
            (1_049, "1K views"),
            (1_050, "1.1K views"),
            (1_234, "1.2K views"),
            (999_949, "999.9K views"),
            (999_950, "1M views"),
            (1_000_000, "1M views"),
            (1_234_567, "1.2M views"),
            (999_949_999, "999.9M views"),
            (999_950_000, "1B views"),
            (1_000_000_000, "1B views"),
            (1_250_000_000, "1.3B views"),
            (u64::MAX, "18446744073.7B views"),
        ] {
            assert_eq!(format_view_count(count), expected, "{count}");
        }
    }

    #[test]
    fn relative_ages_handle_boundaries_plurals_and_future_dates() {
        let now = synthetic_video("date").published_at;
        for (seconds, expected) in [
            (-86_400, "Just now"),
            (0, "Just now"),
            (59, "Just now"),
            (60, "1 minute ago"),
            (120, "2 minutes ago"),
            (3_600, "1 hour ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (2 * 86_400, "2 days ago"),
            (7 * 86_400, "1 week ago"),
            (14 * 86_400, "2 weeks ago"),
            (30 * 86_400, "1 month ago"),
            (60 * 86_400, "2 months ago"),
            (365 * 86_400, "1 year ago"),
            (730 * 86_400, "2 years ago"),
        ] {
            assert_eq!(
                relative_age(now - chrono::Duration::seconds(seconds), now),
                expected
            );
        }
    }

    #[test]
    fn video_details_keep_optional_views_and_duration_out_of_the_age_line() {
        let mut video = synthetic_video("details");
        let now = video.published_at + chrono::Duration::days(1);
        assert_eq!(video_details(&video, now), "1 day ago");
        video.duration = Some(123);
        assert_eq!(video_details(&video, now), "1 day ago");
        video.view_count = Some(1_234);
        assert_eq!(video_details(&video, now), "1.2K views · 1 day ago");
        video.view_count = Some(0);
        assert_eq!(video_details(&video, now), "0 views · 1 day ago");
    }

    #[test]
    fn creator_photos_match_channel_ids_and_legacy_cache_uses_initials() {
        let legacy: LocalState = serde_json::from_str(
            r#"{
            "videos": [{
                "video_id": "Abc_-012345", "title": "legacy",
                "channel_title": "Example channel",
                "published_at": "2024-01-01T00:00:00Z", "thumbnail_url": null
            }]
        }"#,
        )
        .unwrap();
        let mut video = legacy.videos[0].clone();
        let mut subscriptions = vec![Subscription {
            channel_id: "different-channel".into(),
            title: video.channel_title.clone(),
            description: String::new(),
            thumbnail_url: Some("https://example.com/creator.png".into()),
        }];
        assert!(video.channel_id.is_empty());
        assert!(creator_photo_url(&video, &subscriptions).is_none());
        assert_eq!(initials(&video.channel_title), "EC");
        video.channel_id = "channel-a".into();
        assert!(creator_photo_url(&video, &subscriptions).is_none());
        subscriptions[0].channel_id = "channel-a".into();
        assert_eq!(
            creator_photo_url(&video, &subscriptions),
            Some("https://example.com/creator.png")
        );
        subscriptions[0].thumbnail_url = None;
        assert!(creator_photo_url(&video, &subscriptions).is_none());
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
    fn cached_catalog_and_feed_round_trip_without_credentials() {
        let path = synthetic_path("cache-roundtrip");
        let state = LocalState {
            selected_channels: vec!["channel-a".into()],
            subscriptions: Some(vec![Subscription {
                channel_id: "channel-a".into(),
                title: "Example".into(),
                description: "description".into(),
                thumbnail_url: None,
            }]),
            profile: Some(Profile {
                name: "Viewer".into(),
                photo_url: None,
            }),
            videos: vec![synthetic_video("cached video")],
        };
        save_json(&path, &state).unwrap();
        let serialized = fs::read_to_string(&path).unwrap();
        assert!(!serialized.contains("refresh_token"));
        assert!(!serialized.contains("client_secret"));
        let loaded = load_state(&Some(path.clone())).unwrap();
        assert_eq!(loaded.selected_channels, state.selected_channels);
        assert_eq!(loaded.subscriptions.unwrap()[0].channel_id, "channel-a");
        assert_eq!(loaded.profile.unwrap().name, "Viewer");
        assert_eq!(loaded.videos[0].video_id, "Abc_-012345");
        assert_eq!(loaded.videos[0].channel_id, "channel-a");
        fs::remove_file(&path).unwrap();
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
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("Couldn't refresh any"));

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
    fn metadata_batches_101_videos_and_parses_responses() {
        let videos: Vec<_> = (0..101)
            .map(|index| {
                let mut video = synthetic_video("batch");
                video.video_id = format!("{index:011}");
                video
            })
            .collect();
        let cancellation = AtomicBool::new(false);
        let mut batch_sizes = Vec::new();
        let metadata = fetch_video_metadata_with(&videos, &cancellation, |params| {
            assert_eq!(params[0], ("part", "contentDetails,statistics".into()));
            assert_eq!(params[2], ("maxResults", "50".into()));
            let ids = params[1].1.split(',').collect::<Vec<_>>();
            batch_sizes.push(ids.len());
            assert!(ids.len() <= 50);
            Ok(serde_json::json!({
                "items": ids.iter().map(|id| serde_json::json!({
                    "id": id,
                    "contentDetails": {"duration": "PT1M2S"},
                    "statistics": {"viewCount": "1234"}
                })).collect::<Vec<_>>()
            }))
        })
        .unwrap();
        assert_eq!(batch_sizes, [50, 50, 1]);
        assert_eq!(metadata.len(), 101);
        assert_eq!(metadata[0].video_id, "00000000000");
        assert_eq!(metadata[0].duration, Some(62));
        assert_eq!(metadata[0].view_count, Some(1234));
    }

    #[test]
    fn metadata_cancellation_stops_after_in_flight_batch() {
        let videos: Vec<_> = (0..101)
            .map(|index| {
                let mut video = synthetic_video("batch");
                video.video_id = format!("{index:011}");
                video
            })
            .collect();
        let cancellation = AtomicBool::new(false);
        let mut requests = 0;
        let result = fetch_video_metadata_with(&videos, &cancellation, |_| {
            requests += 1;
            cancellation.store(true, Ordering::Relaxed);
            Ok(serde_json::json!({"items": []}))
        });
        assert!(result.is_err());
        assert_eq!(requests, 1);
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
    fn initials_handle_missing_and_unicode_names() {
        assert_eq!(initials("  "), "YT");
        assert_eq!(initials("example"), "E");
        assert_eq!(initials("  example channel extra "), "EC");
        assert_eq!(initials("éclair 日本"), "É日");
    }

    #[test]
    fn profile_uses_channel_photo_and_missing_metadata_falls_back() {
        let profile = profile_from_response(&serde_json::json!({
            "items": [{ "snippet": {
                "title": "Example Channel",
                "thumbnails": {"default": {"url": "https://example.com/avatar.png"}}
            }}]
        }));
        assert_eq!(profile.name, "Example Channel");
        assert_eq!(
            profile.photo_url.as_deref(),
            Some("https://example.com/avatar.png")
        );
        let fallback = profile_from_response(&serde_json::json!({"items": []}));
        assert_eq!(fallback.name, "YouTube");
        assert!(fallback.photo_url.is_none());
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
        app.open_video(&video);
        assert!(app.playing.is_none());
        assert!(app.error.unwrap().contains("Invalid YouTube video ID"));
    }

    #[test]
    fn f5_is_enabled_only_on_the_feed() {
        assert!(feed_shortcuts_enabled(Screen::Feed, false));
        assert!(!feed_shortcuts_enabled(Screen::Feed, true));
        assert!(!feed_shortcuts_enabled(Screen::Login, false));
        assert!(!feed_shortcuts_enabled(Screen::Login, true));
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
    fn grid_columns_fill_available_width_with_equal_cards() {
        for available in [240.0, 760.0, 1100.0, 1600.0] {
            let (columns, width) = grid_layout(available);
            assert!((1..=4).contains(&columns));
            assert!(
                (columns as f32 * width + CARD_GAP * (columns - 1) as f32 - available).abs()
                    < 0.001
            );
        }
    }

    #[test]
    fn bundled_fonts_are_installed_with_builtin_fallbacks() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp::default();
        let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let definitions = ctx.fonts(|fonts| {
            assert!(fonts.has_glyphs(&egui::FontId::proportional(15.0), "Settings · … ▶ →"));
            fonts.lock().fonts.definitions().clone()
        });
        let defaults = egui::FontDefinitions::default();
        let proportional = &definitions.families[&egui::FontFamily::Proportional];
        assert_eq!(proportional[0], "IBM Plex Sans");
        assert_eq!(
            &proportional[1..],
            defaults.families[&egui::FontFamily::Proportional]
        );
        let header = &definitions.families[&egui::FontFamily::Name("Signika".into())];
        assert_eq!(header[0], "Signika");
        assert_eq!(&header[1..], proportional);
        assert_eq!(
            definitions.families[&egui::FontFamily::Monospace],
            defaults.families[&egui::FontFamily::Monospace]
        );
        assert_eq!(
            definitions.font_data["IBM Plex Sans"].font.as_ref(),
            include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")
        );
        assert_eq!(
            definitions.font_data["Signika"].font.as_ref(),
            include_bytes!("../assets/fonts/Signika-Semibold.ttf")
        );
        let brand = header_text(&output, "Feedless");
        assert_eq!(
            brand.galley.job.sections[0].format.font_id,
            egui::FontId::new(24.0, egui::FontFamily::Name("Signika".into()))
        );
    }

    #[test]
    fn long_titles_and_channels_are_elided_in_fixed_rows() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let text = "a very long title or channel ".repeat(30);
            for rows in [1, 2] {
                let galley = ctx.fonts(|fonts| {
                    fonts.layout_job(card_text_job(&text, 212.0, rows, 15.0, Color32::WHITE))
                });
                assert_eq!(galley.rows.len(), rows);
                assert!(galley.elided);
                assert!(galley.rect.width() <= 212.01);
            }
        });
    }

    #[test]
    fn player_is_sixteen_by_nine_and_stays_below_the_header() {
        for size in [
            Vec2::new(760.0, 560.0 + HEADER_HEIGHT),
            Vec2::new(1100.0, 760.0),
            Vec2::new(1600.0, 600.0),
        ] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                playing: Some(synthetic_video("example")),
                ..Default::default()
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.header(ctx);
                let content = ctx.available_rect();
                assert_near(content.top(), HEADER_HEIGHT);
                assert_near(content.bottom(), size.y);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.feed_view(ui, ctx);
                });
                let bounds = app.player_bounds.unwrap();
                assert!(bounds.top() >= content.top());
                assert!(bounds.bottom() <= content.bottom());
                assert!((bounds.width() / bounds.height() - 16.0 / 9.0).abs() < 0.001);
                assert!(bounds.left() >= 0.0 && bounds.right() <= size.x);
            });
        }
    }

    #[test]
    fn card_sizes_do_not_depend_on_title_or_channel_length() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        let short = synthetic_video("short");
        let mut long = synthetic_video(&"a long title ".repeat(100));
        long.channel_title = "a long channel ".repeat(100);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let a = ui
                    .scope(|ui| video_card(ui, &short, None, &mut images, 260.0))
                    .response
                    .rect;
                let b = ui
                    .scope(|ui| video_card(ui, &long, None, &mut images, 260.0))
                    .response
                    .rect;
                assert_eq!(a.size(), b.size());
                assert_eq!(a.width(), 260.0);
                assert_eq!(a.height(), 260.0 * 9.0 / 16.0 + 72.0);
            });
        });
    }

    #[test]
    fn card_hover_feedback_is_thumbnail_only_without_changing_activation() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        let video = synthetic_video("example");
        let mut frame = |events, enabled: bool, clipped: bool| {
            let mut activated = false;
            let output = ctx.run(header_input(760.0, events), |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                egui::CentralPanel::default().show(ctx, |ui| {
                    if !enabled {
                        ui.disable();
                    }
                    if clipped {
                        let mut clip = ui.clip_rect();
                        clip.min.x = ui.next_widget_position().x + 130.0;
                        ui.set_clip_rect(clip);
                    }
                    activated = video_card(ui, &video, None, &mut images, 260.0);
                });
            });
            let card = FEED_FRAME
                .with_borrow_mut(Option::take)
                .unwrap()
                .cards
                .remove(0);
            (output, card, activated)
        };
        let (output, card, _) = frame(vec![], true, false);
        let thumbnail =
            egui::Rect::from_min_size(card.rect.min, Vec2::new(260.0, 260.0 * 9.0 / 16.0));
        let outlined = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(
                    &shape.shape,
                    egui::Shape::Rect(rect) if rect.rect == thumbnail && rect.stroke.width == 2.0
                )
            })
        };
        let text_center = |label| {
            let text = header_text(&output, label);
            text.pos + text.galley.size() / 2.0
        };
        let title = text_center(&video.title);
        for (point, expected) in [
            (thumbnail.center(), true),
            (thumbnail.left_bottom() + Vec2::new(18.0, 26.0), false), // creator avatar
            (title, false),
            (text_center(&video.channel_title), false), // metadata
            (thumbnail.center_bottom() + Vec2::new(0.0, 4.0), false),
            (thumbnail.left_center() - Vec2::new(1.0, 0.0), false),
            (thumbnail.right_center() + Vec2::new(1.0, 0.0), false),
            (thumbnail.center_top() - Vec2::new(0.0, 1.0), false),
            (thumbnail.center_bottom() + Vec2::new(0.0, 1.0), false),
        ] {
            let (output, _, activated) = frame(vec![egui::Event::PointerMoved(point)], true, false);
            assert_eq!(
                output.platform_output.cursor_icon,
                if expected {
                    egui::CursorIcon::PointingHand
                } else {
                    egui::CursorIcon::Default
                },
                "pointer at {point:?}"
            );
            assert_eq!(outlined(&output), expected, "pointer at {point:?}");
            assert!(!activated);
        }
        for (enabled, clipped) in [(false, false), (true, true)] {
            let point = thumbnail.left_center() + Vec2::new(20.0, 0.0);
            // settle the changed clip/enabled state before testing hover.
            let _ = frame(vec![], enabled, clipped);
            let (output, _, activated) =
                frame(vec![egui::Event::PointerMoved(point)], enabled, clipped);
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::Default
            );
            assert!(!outlined(&output));
            assert!(!activated);
        }
        let _ = frame(vec![], true, false);
        for pressed in [true, false] {
            let (_, clicked_card, activated) = frame(
                vec![
                    egui::Event::PointerMoved(title),
                    egui::Event::PointerButton {
                        pos: title,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                true,
                false,
            );
            assert_eq!(clicked_card.id, card.id);
            assert_eq!(clicked_card.rect, card.rect);
            assert_eq!(clicked_card.video_id, video.video_id);
            assert_eq!(activated, !pressed);
        }
        ctx.memory_mut(|memory| memory.request_focus(card.id));
        let (output, _, _) = frame(vec![egui::Event::PointerGone], true, false);
        assert!(outlined(&output));
        assert_eq!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
        let (_, _, activated) = frame(
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
            false,
        );
        assert!(activated);
    }

    #[test]
    fn card_shapes_place_creator_details_below_thumbnail_and_duration_inside_it() {
        for (label, rows) in [("short".to_owned(), 1), ("a long title ".repeat(30), 2)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut images = images::ImageCache::default();
            let mut video = synthetic_video(&label);
            video.published_at = Utc::now() - chrono::Duration::days(2);
            video.duration = Some(123);
            video.view_count = Some(1_234);
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut images, 260.0);
                });
            });
            let thumbnail = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("thumbnail");
            assert_eq!(thumbnail.size(), Vec2::new(260.0, 260.0 * 9.0 / 16.0));
            let avatar = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(circle) if circle.radius == 18.0 => Some(circle),
                    _ => None,
                })
                .expect("creator initials circle");
            assert_eq!(avatar.center.x - avatar.radius, thumbnail.left());
            assert_eq!(avatar.center.y - avatar.radius, thumbnail.bottom() + 8.0);
            let text = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing text {label}"))
            };
            let title = text(&video.title);
            let creator = text(&video.channel_title);
            let metadata = text(" · 1.2K views · 2 days ago");
            assert_eq!(title.pos.x, thumbnail.left() + 48.0);
            assert_eq!(title.pos.y, thumbnail.bottom() + 8.0);
            assert_eq!(title.galley.rows.len(), rows);
            assert_eq!(title.galley.elided, rows == 2);
            assert_eq!(creator.pos.x, title.pos.x);
            assert_near(metadata.pos.x, creator.pos.x + creator.galley.size().x);
            assert_near(creator.pos.y - title.pos.y - title.galley.size().y, 3.0);
            assert_eq!(creator.pos.y, metadata.pos.y);
            assert_eq!(creator.galley.rows.len(), 1);
            assert_eq!(metadata.galley.rows.len(), 1);
            assert!(creator.galley.elided);
            assert!(!metadata.galley.elided);
            assert!(metadata.pos.x + metadata.galley.size().x <= thumbnail.right() + 0.01);
            assert!(metadata.pos.y + metadata.galley.size().y <= thumbnail.bottom() + 72.0);
            let initials = text("EC");
            assert!(initials.pos.x < title.pos.x);
            let badge = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("duration badge");
            assert!(thumbnail.contains_rect(badge));
            assert_eq!(badge.right(), thumbnail.right() - 6.0);
            assert_eq!(badge.bottom(), thumbnail.bottom() - 6.0);
            let duration = text("2:03");
            assert!(badge.contains_rect(egui::Rect::from_min_size(
                duration.pos,
                duration.galley.size()
            )));
            let duration_labels = output
                .shapes
                .iter()
                .filter(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("2:03")
                ))
                .count();
            assert_eq!(duration_labels, 1);

            video.duration = None;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut images, 260.0);
                });
            });
            assert!(!output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220)
            )));
        }
    }

    #[test]
    fn card_metadata_stays_bounded_with_long_channels_missing_views_and_narrow_widths() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        for width in [60.0, 100.0, 180.0, 260.0, 400.0, 700.0] {
            for channel in [String::new(), "X".into(), "a long channel ".repeat(30)] {
                for views in [None, Some(1_234), Some(u64::MAX)] {
                    let mut video = synthetic_video("short");
                    video.channel_title = channel.clone();
                    video.view_count = views;
                    video.published_at = Utc::now() - chrono::Duration::days(2);
                    let output = ctx.run(egui::RawInput::default(), |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            video_card(ui, &video, None, &mut images, width);
                        });
                    });
                    let title = header_text(&output, &video.title);
                    let metadata: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text)
                                if text.fallback_color == ctx.style().visuals.weak_text_color() =>
                            {
                                Some((shape.clip_rect, text))
                            }
                            _ => None,
                        })
                        .collect();
                    assert!(!metadata.is_empty());
                    for (clip, text) in &metadata {
                        assert_eq!(text.galley.rows.len(), 1);
                        assert_near(text.pos.y - title.pos.y - title.galley.size().y, 3.0);
                        assert!(clip.right() <= title.pos.x + width - 48.0 + 0.01);
                        assert!(text.pos.y + text.galley.size().y <= title.pos.y - 8.0 + 72.0);
                        // a glyph can be wider than a tiny card; its paint must still be clipped.
                        let painted = egui::Rect::from_min_size(text.pos, text.galley.size())
                            .intersect(*clip);
                        assert!(painted.right() <= title.pos.x + width - 48.0 + 0.01);
                    }
                    if metadata.len() == 2 {
                        let channel = metadata[0].1;
                        let suffix = metadata[1].1;
                        assert_eq!(channel.galley.job.text, video.channel_title);
                        assert_eq!(
                            suffix.galley.job.text,
                            format!(" · {}", video_details(&video, Utc::now()))
                        );
                        assert!(!suffix.galley.elided);
                        assert_near(suffix.pos.x, channel.pos.x + channel.galley.size().x);
                        assert!(
                            suffix.pos.x + suffix.galley.size().x
                                <= title.pos.x + width - 48.0 + 0.01
                        );
                        if width == 260.0 && video.channel_title.len() > 100 && views == Some(1_234)
                        {
                            assert!(channel.galley.elided);
                        }
                    } else {
                        assert_eq!(metadata.len(), 1);
                        assert_eq!(
                            metadata[0].1.galley.job.text,
                            video_details(&video, Utc::now())
                        );
                        assert!(!metadata[0].1.galley.job.text.starts_with(" · "));
                    }
                }
            }
        }
    }

    #[test]
    fn video_thumbnail_urls_replace_only_known_padded_youtube_variants() {
        let mut video = synthetic_video("cached thumbnail");
        assert!(video_thumbnail_url(&video).is_none());
        for host in ["i.ytimg.com", "i1.ytimg.com", "img.youtube.com"] {
            for (kind, extension) in [("vi", "jpg"), ("vi_webp", "webp")] {
                for variant in [
                    "default",
                    "hqdefault",
                    "sddefault",
                    "0",
                    "1",
                    "2",
                    "3",
                    "hq1",
                    "hq2",
                    "hq3",
                    "sd1",
                    "sd2",
                    "sd3",
                ] {
                    video.thumbnail_url = Some(format!(
                        "https://{host}/{kind}/Abc_-012345/{variant}.{extension}?v=1"
                    ));
                    assert_eq!(
                        video_thumbnail_url(&video).unwrap(),
                        format!("https://{host}/{kind}/Abc_-012345/mqdefault.{extension}?v=1")
                    );
                }
            }
        }
        for source in [
            "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hq720.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/maxresdefault.jpg",
            "https://i.ytimg.com/vi_webp/Abc_-012345/maxresdefault.webp",
            "https://i.ytimg.com/vi/Abc_-012345/mq1.jpg",
            "https://example.com/vi/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com.example.com/vi/Abc_-012345/hqdefault.jpg",
            "https://notytimg.com/vi/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com/vi/invalid/hqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-01234!/hqdefault.jpg",
            "https://i.ytimg.com/other/Abc_-012345/hqdefault.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg/extra",
            "https://i.ytimg.com/vi/Abc_-012345/custom.jpg",
            "https://i.ytimg.com/vi/Abc_-012345/hqdefault.png",
            "https://i.ytimg.com/thumb.jpg",
            "http://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg",
            "not a URL",
        ] {
            video.thumbnail_url = Some(source.into());
            assert_eq!(video_thumbnail_url(&video).unwrap(), source);
        }
    }

    #[test]
    fn cached_thumbnails_are_retained_and_painted_in_full_without_stretching() {
        for size in [[320, 180], [480, 360], [480, 200], [180, 320]] {
            let ctx = egui::Context::default();
            let source = "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg";
            let resolved = "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg";
            let mut video = synthetic_video("cached thumbnail");
            video.thumbnail_url = Some(source.into());
            video.duration = Some(123);
            let mut app = FeedlessApp {
                videos: vec![video.clone()],
                profile: Profile {
                    photo_url: Some(source.into()),
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut image = egui::ColorImage::new(size, Color32::WHITE);
            for (index, color) in [
                (0, Color32::RED),
                (size[0] - 1, Color32::GREEN),
                (size[0] * (size[1] - 1), Color32::BLUE),
                (size[0] * size[1] - 1, Color32::YELLOW),
            ] {
                image.pixels[index] = color;
            }
            let texture = ctx.load_texture("thumbnail", image, egui::TextureOptions::LINEAR);
            app.images.insert_texture(resolved, texture.clone());
            let avatar = ctx.load_texture(
                "avatar",
                egui::ColorImage::new([42, 42], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            app.images.insert_texture(source, avatar);
            app.retain_images();
            assert!(app.images.get(&ctx, resolved).is_some());
            assert!(
                app.images.get(&ctx, source).is_some(),
                "avatar URL was changed"
            );
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut app.images, 260.0);
                });
            });
            let fitted = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill_texture_id == texture.id() => Some(rect),
                    _ => None,
                })
                .expect("resolved thumbnail texture");
            let slot = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                fitted.uv,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
            );
            assert_eq!(fitted.rect.center(), slot.center());
            assert!(slot.contains_rect(fitted.rect));
            assert_near(fitted.rect.aspect_ratio(), size[0] as f32 / size[1] as f32);
            assert!(
                (fitted.rect.width() - slot.width()).abs() < 0.001
                    || (fitted.rect.height() - slot.height()).abs() < 0.001
            );
            if size == [320, 180] {
                assert_eq!(fitted.rect, slot);
            }
            let duration = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                duration.right_bottom(),
                slot.right_bottom() - Vec2::splat(6.0)
            );
        }
    }

    #[test]
    fn bundled_logos_keep_transparency_aspect_and_icon_sizes() {
        let header = image::load_from_memory(include_bytes!("../assets/header-logo.png"))
            .unwrap()
            .into_rgba8();
        let header_dark = image::load_from_memory(include_bytes!("../assets/header-logo-dark.png"))
            .unwrap()
            .into_rgba8();
        let icon_bytes = include_bytes!("../assets/icon.png");
        let icon = image::load_from_memory(icon_bytes).unwrap().into_rgba8();
        assert_eq!(header.dimensions(), (634, 443));
        assert_eq!(header_dark.dimensions(), (634, 443));
        assert_eq!(icon.dimensions(), (256, 256));
        for image in [&header, &header_dark, &icon] {
            for x in [0, image.width() - 1] {
                for y in [0, image.height() - 1] {
                    assert_eq!(image.get_pixel(x, y).0[3], 0);
                }
            }
            let opaque: Vec<_> = image
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0[3] > 128)
                .map(|(x, y, _)| (x, y))
                .collect();
            let left = opaque.iter().map(|(x, _)| *x).min().unwrap();
            let right = opaque.iter().map(|(x, _)| *x).max().unwrap();
            let top = opaque.iter().map(|(_, y)| *y).min().unwrap();
            let bottom = opaque.iter().map(|(_, y)| *y).max().unwrap();
            assert!(left > 0 && right < image.width() - 1);
            assert!(top > 0 && bottom < image.height() - 1);
            assert!((left + right).abs_diff(image.width() - 1) <= 1);
            assert!((top + bottom).abs_diff(image.height() - 1) <= 1);
            let aspect = (right - left + 1) as f32 / (bottom - top + 1) as f32;
            assert!((aspect - 634.0 / 443.0).abs() < 0.02);
        }
        let runtime_icon = eframe::icon_data::from_png_bytes(icon_bytes).unwrap();
        assert_eq!((runtime_icon.width, runtime_icon.height), (256, 256));
        assert_eq!(runtime_icon.rgba, icon.as_raw().as_slice());

        let ico = include_bytes!("../assets/icon.ico");
        let u16_at = |offset| u16::from_le_bytes(ico[offset..offset + 2].try_into().unwrap());
        let u32_at =
            |offset| u32::from_le_bytes(ico[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(u16_at(0), 0);
        assert_eq!(u16_at(2), 1);
        assert_eq!(u16_at(4), 7);
        for (index, size) in [16, 24, 32, 48, 64, 128, 256].into_iter().enumerate() {
            let entry = 6 + index * 16;
            let dimension = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
            assert_eq!(dimension(ico[entry]), size);
            assert_eq!(dimension(ico[entry + 1]), size);
            let offset = u32_at(entry + 12);
            let frame = image::load_from_memory(&ico[offset..offset + u32_at(entry + 8)])
                .unwrap()
                .into_rgba8();
            assert_eq!(frame.dimensions(), (size, size));
            assert_eq!(frame.get_pixel(0, 0).0[3], 0);
            if size == 256 {
                assert_eq!(frame, icon);
            }
        }
    }

    #[test]
    fn header_logo_follows_active_theme_and_reuses_texture() {
        let logos = [
            include_bytes!("../assets/header-logo.png").as_slice(),
            include_bytes!("../assets/header-logo-dark.png").as_slice(),
        ]
        .map(|bytes| {
            let image = image::load_from_memory(bytes).unwrap().into_rgba8();
            egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            )
        });
        assert_ne!(logos[0], logos[1]);
        for screen in [Screen::Login, Screen::Feed] {
            let ctx = egui::Context::default();
            configure_ui(&ctx);
            let mut app = FeedlessApp {
                screen,
                ..Default::default()
            };
            let mut previous = None;
            for theme in Theme::ALL.into_iter().chain([Theme::LightViolet]) {
                super::apply_theme(&ctx, theme);
                let dark = theme.palette().dark;
                assert_eq!(app.preferences.theme, Theme::default());
                for _ in 0..2 {
                    let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
                    let logo = app.header_logo.as_ref().unwrap();
                    let upload = output
                        .textures_delta
                        .set
                        .iter()
                        .find(|(id, _)| *id == logo.id());
                    if let Some((was_dark, id)) = previous {
                        if was_dark == dark {
                            assert_eq!(logo.id(), id);
                            assert!(upload.is_none());
                            assert!(!output.textures_delta.free.contains(&id));
                        } else {
                            assert_ne!(logo.id(), id);
                            assert!(output.textures_delta.free.contains(&id));
                        }
                    }
                    if previous.is_none_or(|(was_dark, _)| was_dark != dark) {
                        let (_, delta) = upload.expect("logo uploaded on category change");
                        assert_eq!(delta.pos, None);
                        assert_eq!(delta.options, egui::TextureOptions::LINEAR);
                        match &delta.image {
                            egui::ImageData::Color(image) => {
                                assert_eq!(image.as_ref(), &logos[usize::from(dark)]);
                            }
                            _ => panic!("logo must upload color pixels"),
                        }
                    }
                    assert_eq!(
                        logo.name(),
                        if dark {
                            "header logo dark"
                        } else {
                            "header logo"
                        }
                    );
                    let (mesh, clip) = header_logo_shape(&output, &app);
                    assert!(clip.contains_rect(mesh.calc_bounds()));
                    assert_near(mesh.calc_bounds().aspect_ratio(), 634.0 / 443.0);
                    previous = Some((dark, logo.id()));
                }
            }
        }
    }

    #[test]
    fn header_logo_survives_image_retention_and_logout_reset() {
        for theme in [Theme::LightViolet, Theme::DarkViolet] {
            let ctx = egui::Context::default();
            configure_ui(&ctx);
            super::apply_theme(&ctx, theme);
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                ..Default::default()
            };
            assert!(app.header_logo.is_none());
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
            let id = app.header_logo.as_ref().unwrap().id();
            app.retain_images();
            let (tx, rx) = mpsc::channel();
            app.event_rx = Some(rx);
            tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
            app.poll_events(&ctx);
            assert_eq!(app.screen, Screen::Login);
            for _ in 0..2 {
                let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
                assert_eq!(app.header_logo.as_ref().unwrap().id(), id);
                assert!(output
                    .textures_delta
                    .set
                    .iter()
                    .all(|(texture, _)| *texture != id));
                assert!(!output.textures_delta.free.contains(&id));
                header_logo_shape(&output, &app);
            }
        }
    }

    #[test]
    fn shared_header_has_only_brand_and_avatar_with_equal_side_insets() {
        for screen in [Screen::Login, Screen::Feed] {
            for (settings_open, with_photo) in [false, true]
                .into_iter()
                .flat_map(|settings| [false, true].map(|photo| (settings, photo)))
            {
                for (viewport_width, scale) in [300.0, 760.0, 1100.0]
                    .into_iter()
                    .flat_map(|width| [1.0, 1.5, 2.0].map(|scale| (width, scale)))
                {
                    let ctx = egui::Context::default();
                    apply_theme(&ctx);
                    ctx.set_zoom_factor(scale);
                    let _ = ctx.run(header_input(viewport_width, vec![]), |_| {});
                    let width = viewport_width / scale;
                    let mut app = FeedlessApp {
                        screen,
                        settings_open,
                        profile: Profile {
                            name: "a very long username ".repeat(30),
                            photo_url: None,
                        },
                        ..Default::default()
                    };
                    if with_photo {
                        let url = "https://example.com/avatar.png";
                        app.profile.photo_url = Some(url.into());
                        app.images.insert_texture(
                            url,
                            ctx.load_texture(
                                "profile",
                                egui::ColorImage::new([42, 42], Color32::WHITE),
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                    for _ in 0..2 {
                        let output = ctx.run(header_input(width, vec![]), |ctx| {
                            app.header(ctx);
                            assert_near(ctx.available_rect().top(), HEADER_HEIGHT);
                            assert_near(ctx.available_rect().bottom(), 760.0);
                        });
                        let brand = header_text(&output, "Feedless");
                        let (logo, clip) = header_logo_shape(&output, &app);
                        let logo_rect = logo.calc_bounds();
                        let rendered_title =
                            brand.galley.mesh_bounds.translate(brand.pos.to_vec2());
                        assert_near(logo_rect.height(), 36.0);
                        assert!(
                            app.header_logo.as_ref().unwrap().size()[1] as f32
                                >= rendered_title.height() * 3.0
                        );
                        assert_near(logo_rect.width() / logo_rect.height(), 634.0 / 443.0);
                        assert_near(logo_rect.center().y, rendered_title.center().y);
                        assert_near(logo_rect.center().y, HEADER_HEIGHT / 2.0);
                        assert_near(rendered_title.left() - logo_rect.right(), 4.0);
                        assert!(clip.contains_rect(logo_rect));
                        assert!(logo.vertices.iter().all(|vertex| {
                            (0.0..=1.0).contains(&vertex.uv.x) && (0.0..=1.0).contains(&vertex.uv.y)
                        }));
                        assert_eq!(logo.vertices[0].uv, egui::pos2(0.0, 0.0));
                        assert_eq!(logo.vertices[3].uv, egui::pos2(1.0, 1.0));
                        let title_format = &brand.galley.job.sections[0].format;
                        assert_eq!(title_format.color, Color32::WHITE);
                        assert_eq!(title_format.font_id.size, 24.0);
                        assert_eq!(
                            title_format.font_id.family,
                            egui::FontFamily::Name("Signika".into())
                        );
                        assert!(brand.pos.x >= 0.0 && brand.pos.y < HEADER_HEIGHT);
                        let avatar = output.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle) if circle.radius == 21.0 => Some(
                                egui::Rect::from_center_size(circle.center, Vec2::splat(42.0)),
                            ),
                            egui::Shape::Rect(rect) if rect.rect.size() == Vec2::splat(42.0) => {
                                Some(rect.rect)
                            }
                            _ => None,
                        });
                        if screen == Screen::Login {
                            assert!(avatar.is_none());
                            continue;
                        }
                        let avatar = avatar.unwrap();
                        assert_eq!(avatar.size(), Vec2::splat(42.0));
                        assert!(avatar.right() <= width);
                        assert!(avatar.top() >= 0.0);
                        assert!(avatar.bottom() <= HEADER_HEIGHT);
                        assert_near(logo_rect.left(), width - avatar.right());
                        assert_near(avatar.center().y, HEADER_HEIGHT / 2.0);
                        let avatar_left = avatar.left();
                        assert!(clip.right() <= avatar_left - 10.0 + 0.001);
                        if width >= 300.0 {
                            assert!(rendered_title.right() < avatar_left);
                            assert!(clip.contains_rect(rendered_title));
                        }
                        assert!(!output.shapes.iter().any(|shape| matches!(
                            &shape.shape,
                            egui::Shape::Text(text)
                                if text.galley.job.text != "Feedless"
                                    && text.galley.job.text != initials(&app.profile.name)
                        )));
                        assert!(!output.shapes.iter().any(|shape| matches!(
                            &shape.shape,
                            egui::Shape::Rect(rect)
                                if rect.fill == Color32::from_gray(30)
                                    || rect.fill == Color32::from_gray(42)
                        )));
                    }
                }
            }
        }
    }

    fn header_logo_shape<'a>(
        output: &'a egui::FullOutput,
        app: &FeedlessApp,
    ) -> (&'a egui::epaint::Mesh, egui::Rect) {
        let texture_id = app.header_logo.as_ref().expect("header logo loaded").id();
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                    Some((mesh, shape.clip_rect))
                }
                _ => None,
            })
            .expect("header logo painted")
    }

    fn header_input(width: f32, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(width, 760.0),
            )),
            events,
            ..Default::default()
        }
    }

    fn header_text<'a>(output: &'a egui::FullOutput, label: &str) -> &'a egui::epaint::TextShape {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text {label}"))
    }

    #[test]
    fn avatar_opens_a_compact_constrained_popup_during_playback() {
        for with_photo in [false, true] {
            for (viewport_width, scale) in [300.0, 760.0, 1100.0]
                .into_iter()
                .flat_map(|width| [1.0, 1.5, 2.0].map(|scale| (width, scale)))
            {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                ctx.set_zoom_factor(scale);
                let _ = ctx.run(header_input(viewport_width, vec![]), |_| {});
                let width = viewport_width / scale;
                ctx.style_mut(|style| style.animation_time = 0.0);
                let mut app = FeedlessApp {
                    screen: Screen::Feed,
                    playing: Some(synthetic_video("example")),
                    ..Default::default()
                };
                if with_photo {
                    let url = "https://example.com/avatar.png";
                    app.profile.photo_url = Some(url.into());
                    app.images.insert_texture(
                        url,
                        ctx.load_texture(
                            "profile",
                            egui::ColorImage::new([42, 42], Color32::WHITE),
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
                let output = ctx.run(header_input(width, vec![]), |ctx| app.header(ctx));
                let avatar = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle) if circle.radius == 21.0 => Some(
                            egui::Rect::from_center_size(circle.center, Vec2::splat(42.0)),
                        ),
                        egui::Shape::Rect(rect) if rect.rect.size() == Vec2::splat(42.0) => {
                            assert_eq!(rect.rounding, egui::Rounding::same(21.0));
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("profile avatar");
                let (logo, clip) = header_logo_shape(&output, &app);
                assert_near(logo.calc_bounds().left(), width - avatar.right());
                assert!(clip.right() <= avatar.left() - 10.0 + 0.001);
                let center = avatar.center();
                assert!(center.x > width / 2.0 && center.y < HEADER_HEIGHT);
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                assert!(!hovered.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Circle(circle) if circle.radius == 23.0
                )));
                for pressed in [true, false] {
                    let _ = ctx.run(
                        header_input(
                            width,
                            vec![
                                egui::Event::PointerMoved(center),
                                egui::Event::PointerButton {
                                    pos: center,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        ),
                        |ctx| app.header(ctx),
                    );
                }
                assert!(app.profile_open);
                let output = ctx.run(header_input(width, vec![]), |ctx| app.header(ctx));
                for label in ["Settings", "Log out"] {
                    let text = header_text(&output, label);
                    assert_eq!(text.galley.rows.len(), 1);
                    assert!(!text.galley.elided);
                    assert!(text.pos.y >= HEADER_HEIGHT - 8.0);
                    assert!(text.pos.x >= 0.0);
                    assert!(text.pos.x + text.galley.size().x <= width);
                }
                let popup = output
                    .shapes
                    .iter()
                    .flat_map(|shape| match &shape.shape {
                        egui::Shape::Vec(shapes) => shapes.as_slice(),
                        shape => std::slice::from_ref(shape),
                    })
                    .find_map(|shape| match shape {
                        egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.window_fill => {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("popup frame");
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 760.0))
                        .expand(1.0 / ctx.pixels_per_point())
                        .contains_rect(popup),
                    "viewport={viewport_width}, scale={scale}, width={width}, screen={:?}, popup={popup:?}",
                    ctx.screen_rect(),
                );
                assert!(popup.top() >= avatar.bottom());
                assert_near(popup.width(), 200.0_f32.min(width - 8.0));
                assert!(app.playing.is_some());
                let settings = header_text(&output, "Settings");
                let settings_center = settings.pos + settings.galley.size() / 2.0;
                let item_rect = |output: &egui::FullOutput, point| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect)
                                if rect.rect.contains(point)
                                    && rect.rect.height() >= 32.0
                                    && rect.rect.top() >= HEADER_HEIGHT - 8.0 =>
                            {
                                Some(*rect)
                            }
                            _ => None,
                        })
                        .expect("menu item rectangle")
                };
                for label in ["Settings", "Log out"] {
                    let text = header_text(&output, label);
                    let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                    let row = item_rect(&output, bounds.center()).rect;
                    assert!(row.contains_rect(bounds));
                    assert!(popup.contains_rect(row));
                    let margin = egui::Frame::popup(&ctx.style()).total_margin().sum().x;
                    assert_near(row.width(), popup.width() - margin);
                    assert_near(row.height(), 32.0);
                    assert_near(bounds.left() - row.left(), 12.0);
                    assert!(row.right() - bounds.right() >= 12.0 - 0.1);
                    assert_eq!(text.galley.job.sections[0].leading_space, 24.0);
                    let color = text.galley.job.sections[0].format.color;
                    if label == "Settings" {
                        for radius in [2.0, 5.0] {
                            assert!(output.shapes.iter().any(|shape| matches!(
                                &shape.shape,
                                egui::Shape::Circle(circle)
                                    if circle.radius == radius
                                        && row.contains(circle.center)
                                        && circle.stroke == Stroke::new(1.5_f32, color)
                            )));
                        }
                        assert_eq!(
                            output
                                .shapes
                                .iter()
                                .filter(|shape| matches!(
                                    &shape.shape,
                                    egui::Shape::LineSegment { points, stroke }
                                        if row.contains(points[0]) && row.contains(points[1])
                                            && *stroke == Stroke::new(1.5_f32, color).into()
                                ))
                                .count(),
                            8
                        );
                    } else {
                        assert_eq!(color, Color32::from_rgb(255, 120, 120));
                        for points in [3, 4] {
                            assert!(output.shapes.iter().any(|shape| matches!(
                                &shape.shape,
                                egui::Shape::Path(path)
                                    if path.points.len() == points
                                        && path.points.iter().all(|point| row.contains(*point))
                                        && path.stroke == Stroke::new(1.5_f32, color).into()
                            )));
                        }
                    }
                }
                assert_eq!(
                    item_rect(&output, settings_center).fill,
                    Color32::TRANSPARENT
                );
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(settings_center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                let settings_rect = item_rect(&hovered, settings_center);
                assert_eq!(settings_rect.fill, Color32::from_gray(40));
                assert_eq!(settings_rect.stroke, Stroke::NONE);
                let pressed = ctx.run(
                    header_input(
                        width,
                        vec![egui::Event::PointerButton {
                            pos: settings_center,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    ),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    item_rect(&pressed, settings_center).fill,
                    Color32::from_gray(55)
                );
                assert_eq!(item_rect(&pressed, settings_center).stroke, Stroke::NONE);
                let _ = ctx.run(
                    header_input(
                        width,
                        vec![
                            egui::Event::PointerMoved(center),
                            egui::Event::PointerButton {
                                pos: center,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    ),
                    |ctx| app.header(ctx),
                );
                assert!(!app.settings_open);
                let logout = header_text(&output, "Log out");
                let logout_center = logout.pos + logout.galley.size() / 2.0;
                let settings_row = item_rect(&output, settings_center).rect;
                let logout_row = item_rect(&output, logout_center).rect;
                assert_near(settings_row.height(), 32.0);
                assert_near(logout_row.height(), 32.0);
                let separator_y = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, .. }
                            if points[0].y > settings_row.bottom()
                                && points[0].y < logout_row.top()
                                && points[0].y == points[1].y =>
                        {
                            Some(points[0].y)
                        }
                        _ => None,
                    })
                    .expect("separator between menu rows");
                let above = separator_y - settings_row.bottom();
                let below = logout_row.top() - separator_y;
                let tolerance = 1.0 / ctx.pixels_per_point() + 0.001;
                assert!((above - 3.0).abs() <= tolerance, "gap above: {above}");
                assert!((below - 3.0).abs() <= tolerance, "gap below: {below}");
                assert!((above - below).abs() <= tolerance);
                assert_eq!(ctx.style().spacing.item_spacing.y, 10.0);
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(logout_center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                app.active_job = Some(ActiveJob::Subscriptions);
                for pressed in [true, false] {
                    let disabled = ctx.run(
                        header_input(
                            width,
                            vec![
                                egui::Event::PointerMoved(logout_center),
                                egui::Event::PointerButton {
                                    pos: logout_center,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        ),
                        |ctx| app.header(ctx),
                    );
                    assert_ne!(
                        disabled.platform_output.cursor_icon,
                        egui::CursorIcon::PointingHand
                    );
                    assert_eq!(
                        item_rect(&disabled, logout_center).fill,
                        Color32::TRANSPARENT
                    );
                    let text = header_text(&disabled, "Log out");
                    let color = text.galley.rows[0].visuals.mesh.vertices[0].color;
                    assert_ne!(color, Color32::from_rgb(255, 120, 120));
                    assert!(color.r() > color.g() && color.r() > color.b());
                    let row = item_rect(&disabled, logout_center).rect;
                    assert!(disabled.shapes.iter().any(|shape| matches!(
                        &shape.shape,
                        egui::Shape::Path(path)
                            if path.points.len() == 4
                                && path.points.iter().all(|point| row.contains(*point))
                                && path.stroke == Stroke::new(1.5_f32, color).into()
                    )));
                }
                assert!(app.profile_open);
                assert!(app.playing.is_some());
                assert!(app.event_rx.is_none());
            }
        }
    }

    #[test]
    fn profile_menu_supports_keyboard_focus_and_settings_activation() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("example")),
            ..Default::default()
        };
        let key = |key| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let focused = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        let avatar = ctx
            .memory(|memory| memory.focused())
            .expect("profile focus");
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Circle(circle)
                if circle.radius == 23.0 && circle.stroke == Stroke::new(1.0_f32, VIOLET)
        )));
        assert!(focused.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::FocusGained(info)
                if info.label.as_deref() == Some("Profile menu: YouTube")
        )));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Enter)), |ctx| {
            app.header(ctx)
        });
        assert!(app.profile_open);
        let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        assert_ne!(ctx.memory(|memory| memory.focused()), Some(avatar));
        let focused = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        assert!(focused.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::FocusGained(info)
                if info.label.as_deref() == Some("Settings")
                    && info.typ == egui::WidgetType::Button && info.enabled
        )));
        let settings = header_text(&focused, "Settings");
        let center = settings.pos + settings.galley.size() / 2.0;
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Rect(rect)
                if rect.rect.contains(center) && rect.fill == Color32::from_gray(55)
                    && rect.stroke == Stroke::NONE
        )));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Enter)), |ctx| {
            app.header(ctx)
        });
        assert!(app.settings_open);
        assert!(!app.profile_open);
        assert!(app.playing.is_none());
    }

    #[test]
    fn logout_menu_button_preserves_native_keyboard_and_accessible_label() {
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    profile_menu_button(ui, "Log out", enabled).request_focus();
                });
            });
            let output = ctx.run(
                header_input(
                    760.0,
                    vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                ),
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let response = profile_menu_button(ui, "Log out", enabled);
                        assert_eq!(response.enabled(), enabled);
                        assert_eq!(response.clicked(), enabled);
                    });
                },
            );
            assert_eq!(
                output.platform_output.events.iter().any(|event| matches!(
                    event,
                    egui::output::OutputEvent::Clicked(info)
                        if info.label.as_deref() == Some("Log out")
                            && info.typ == egui::WidgetType::Button && info.enabled
                )),
                enabled
            );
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
        app.open_settings();
        app
    }

    fn settings_frame(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        if app.settings_open
            && egui::containers::AreaState::load(ctx, egui::Id::new("settings_popup")).is_none()
        {
            // settle geometry and the native fade-in before input; never replay events.
            let frames = (ctx.style().animation_time * 60.0).ceil() as usize + 2;
            for _ in 0..frames {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ctx| {
                        app.header(ctx);
                        app.central_panel(ctx);
                        app.settings_popup(ctx);
                    },
                );
            }
        }
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                app.header(ctx);
                app.central_panel(ctx);
                app.settings_popup(ctx);
            },
        )
    }

    fn settings_content_rect(ctx: &egui::Context) -> egui::Rect {
        egui::containers::AreaState::load(ctx, egui::Id::new("settings_popup"))
            .expect("settings popup")
            .rect()
            .shrink2(egui::Frame::window(&ctx.style()).total_margin().sum() * 0.5)
    }

    fn settings_click(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        point: egui::Pos2,
    ) -> egui::FullOutput {
        settings_frame(
            ctx,
            app,
            ctx.screen_rect().size(),
            vec![egui::Event::PointerMoved(point)],
        );
        let mut output = None;
        for pressed in [true, false] {
            output = Some(settings_frame(
                ctx,
                app,
                ctx.screen_rect().size(),
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            ));
        }
        output.unwrap()
    }

    fn settings_row_rect(output: &egui::FullOutput, title: &str) -> egui::Rect {
        let text = header_text(output, title);
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.height() == 48.0 && rect.rect.contains(text.pos) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("channel row")
    }

    fn has_text(output: &egui::FullOutput, label: &str) -> bool {
        output.shapes.iter().any(|shape| {
            matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.job.text == label
            )
        })
    }

    fn swatch_center(output: &egui::FullOutput, theme: Theme) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.radius == 16.0 && circle.fill == theme.palette().background =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .expect("theme swatch")
    }

    fn key_press(key: egui::Key) -> Vec<egui::Event> {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec()
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color: Color32| {
            [color.r(), color.g(), color.b()]
                .into_iter()
                .zip([0.2126, 0.7152, 0.0722])
                .map(|(channel, weight)| {
                    let channel = f32::from(channel) / 255.0;
                    let linear = if channel <= 0.04045 {
                        channel / 12.92
                    } else {
                        ((channel + 0.055) / 1.055).powf(2.4)
                    };
                    linear * weight
                })
                .sum::<f32>()
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn ten_unique_palettes_have_readable_text_accents_and_buttons() {
        let mut ids = HashSet::new();
        let mut colors = HashSet::new();
        let mut dark = 0;
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        for theme in Theme::ALL {
            let palette = theme.palette();
            assert!(ids.insert(serde_json::to_string(&theme).unwrap()));
            assert!(colors.insert((palette.background, palette.accent)));
            dark += usize::from(palette.dark);
            super::apply_theme(&ctx, theme);
            let visuals = &ctx.style().visuals;
            assert_eq!(visuals.dark_mode, palette.dark);
            assert_eq!(visuals.panel_fill, palette.background);
            assert_eq!(visuals.selection.bg_fill, palette.accent);
            for (foreground, background) in [
                (visuals.text_color(), palette.background),
                (visuals.strong_text_color(), palette.background),
                (visuals.weak_text_color(), palette.background),
                (palette.accent, palette.background),
                (palette.accent, visuals.faint_bg_color),
                (visuals.error_fg_color, palette.background),
                (visuals.error_fg_color, visuals.window_fill),
                (visuals.selection.stroke.color, palette.accent),
                (
                    visuals.widgets.inactive.text_color(),
                    visuals.widgets.inactive.weak_bg_fill,
                ),
                (
                    visuals.widgets.hovered.text_color(),
                    visuals.widgets.hovered.weak_bg_fill,
                ),
                (
                    visuals.widgets.active.text_color(),
                    visuals.widgets.active.weak_bg_fill,
                ),
            ] {
                assert!(
                    contrast(foreground, background) >= 4.5,
                    "{}: {foreground:?} on {background:?}",
                    palette.name
                );
            }
        }
        assert_eq!(ids.len(), 10);
        assert_eq!(dark, 5);
        assert_eq!(Theme::default(), Theme::DarkViolet);
        assert_eq!(
            Theme::default().palette().background,
            Color32::from_gray(17)
        );
        assert_eq!(Theme::default().palette().accent, VIOLET);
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
            assert_eq!(value.as_object().unwrap().len(), 1);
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
            .contains("Could not save theme preferences"));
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
    fn preference_errors_survive_successful_feed_events_before_alert_paint() {
        for startup_read in [false, true] {
            let directory = synthetic_path("preference-feed-race").with_extension("");
            let state_path = Some(directory.join("state.json"));
            fs::create_dir_all(preferences_path(&state_path).unwrap()).unwrap();
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let owner = FeedOwnerHandle::new();
            let cancellation = owner.cancellation();
            let (tx, rx) = mpsc::channel();
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                selected_channels: HashSet::from(["channel-a".into()]),
                videos: vec![synthetic_video("previous feed")],
                state_path,
                feed_owner: Some(owner),
                event_rx: Some(rx),
                active_job: Some(ActiveJob::Feed),
                error: Some("previous feed error".into()),
                ..Default::default()
            };
            if startup_read {
                app.restore_preferences(&ctx);
            } else {
                app.set_theme(&ctx, Theme::LightTeal);
            }
            let expected_theme = if startup_read {
                Theme::DarkViolet
            } else {
                Theme::LightTeal
            };
            let preference_error = app.preference_error.clone().unwrap();
            assert!(preference_error.contains(if startup_read {
                "Could not read theme preferences"
            } else {
                "Could not save theme preferences"
            }));
            assert_eq!(app.error.as_deref(), Some("previous feed error"));
            tx.send(Event::Feed {
                owner: cancellation,
                result: Ok((
                    rss::FeedResult {
                        videos: vec![synthetic_video("updated feed")],
                        successful_channels: 1,
                        failed_channels: 0,
                    },
                    vec!["channel-a".into()],
                )),
            })
            .unwrap();
            let output = ctx.run(header_input(760.0, vec![]), |ctx| {
                app.poll_events(ctx);
                app.header(ctx);
                app.central_panel(ctx);
            });
            assert!(!app.busy());
            assert_eq!(app.videos[0].title, "updated feed");
            assert_eq!(
                load_state(&app.state_path).unwrap().videos[0].title,
                "updated feed"
            );
            assert_eq!(app.preferences.theme, expected_theme);
            assert_eq!(
                ctx.style().visuals.panel_fill,
                expected_theme.palette().background
            );
            assert_eq!(
                app.preference_error.as_deref(),
                Some(preference_error.as_str())
            );
            assert!(app.error.is_none());
            assert!(has_text(&output, &preference_error));
            assert!(!has_text(&output, "previous feed error"));
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn successful_preference_operations_clear_only_their_own_error() {
        let directory = synthetic_path("preference-recovery").with_extension("");
        let state_path = Some(directory.join("state.json"));
        let path = preferences_path(&state_path).unwrap();
        fs::create_dir_all(&path).unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp {
            state_path,
            error: Some("unrelated error".into()),
            ..Default::default()
        };
        app.set_theme(&ctx, Theme::LightBlue);
        let failure = app.preference_error.clone().unwrap();
        let output = ctx.run(header_input(760.0, vec![]), |ctx| {
            app.header(ctx);
            app.central_panel(ctx);
        });
        assert!(has_text(&output, "unrelated error"));
        assert!(has_text(&output, &failure));
        fs::remove_dir(&path).unwrap();
        app.set_theme(&ctx, Theme::LightTeal);
        assert!(app.preference_error.is_none());
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
        assert_eq!(
            load_preferences(&app.state_path).unwrap().theme,
            Theme::LightTeal
        );
        let output = ctx.run(header_input(760.0, vec![]), |ctx| {
            app.header(ctx);
            app.central_panel(ctx);
        });
        assert!(has_text(&output, "unrelated error"));
        assert!(!has_text(&output, &failure));
        fs::write(&path, "{").unwrap();
        app.restore_preferences(&ctx);
        assert!(app.preference_error.is_some());
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
        save_json(
            &path,
            &Preferences {
                theme: Theme::LightRose,
            },
        )
        .unwrap();
        app.restore_preferences(&ctx);
        assert!(app.preference_error.is_none());
        assert_eq!(app.preferences.theme, Theme::LightRose);
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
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
    fn swatches_switch_by_mouse_and_keyboard_without_applying_channels_or_cancelling_work() {
        for count in [0, 3] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let directory = synthetic_path("theme-input").with_extension("");
            let mut app = settings_app(count);
            app.state_path = Some(directory.join("state.json"));
            app.active_job = Some(ActiveJob::Feed);
            app.settings_selection.clear();
            let selection = app.selected_channels.clone();
            let owner = FeedOwnerHandle::new();
            let cancellation = owner.cancellation();
            app.feed_owner = Some(owner);
            let size = Vec2::new(760.0, 624.0);
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            let center = swatch_center(&output, Theme::LightTeal);
            settings_click(&ctx, &mut app, center);
            assert_eq!(app.preferences.theme, Theme::LightTeal);
            assert_eq!(
                load_preferences(&app.state_path).unwrap().theme,
                Theme::LightTeal
            );
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            assert_eq!(
                ctx.style().visuals.panel_fill,
                Theme::LightTeal.palette().background
            );
            assert_eq!(has_text(&output, "Apply selection"), count > 0);
            let id = egui::Id::new(("theme", Theme::DarkAmber));
            ctx.memory_mut(|memory| memory.request_focus(id));
            let focused = settings_frame(&ctx, &mut app, size, vec![]);
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
            assert!(focused.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Circle(circle) if circle.radius == 21.0
            )));
            for (key, theme) in [
                (egui::Key::Enter, Theme::DarkAmber),
                (egui::Key::Space, Theme::DarkRose),
            ] {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("theme", theme))));
                settings_frame(&ctx, &mut app, size, vec![]);
                settings_frame(&ctx, &mut app, size, key_press(key));
                assert_eq!(app.preferences.theme, theme);
                assert_eq!(load_preferences(&app.state_path).unwrap().theme, theme);
            }
            assert!(app.settings_open);
            assert!(app.busy());
            assert!(!cancellation.load(Ordering::Relaxed));
            assert_eq!(app.selected_channels, selection);
            assert!(app.settings_selection.is_empty());
            assert!(!app.state_path.as_ref().unwrap().exists());
            assert!(app.error.is_none());
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn keyboard_tabs_through_all_swatches_with_selected_and_hover_descriptions() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let mut app = settings_app(0);
        let size = Vec2::new(760.0, 624.0);
        settings_frame(&ctx, &mut app, size, vec![]);
        let mut reached = HashSet::new();
        for _ in 0..15 {
            let output = settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
            for theme in Theme::ALL {
                if ctx.memory(|memory| memory.focused()) == Some(egui::Id::new(("theme", theme))) {
                    reached.insert(theme);
                    assert!(output.platform_output.events.iter().any(|event| matches!(
                        event, egui::output::OutputEvent::FocusGained(info)
                            if info.label.as_deref() == Some(format!("{} theme", theme.palette().name).as_str())
                                && info.selected == Some(theme == app.preferences.theme)
                    )));
                }
            }
        }
        assert_eq!(reached.len(), 10);
        ctx.memory_mut(|memory| memory.surrender_focus(memory.focused().unwrap()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let center = swatch_center(&output, Theme::DarkViolet);
        for _ in 0..3 {
            settings_frame(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::PointerMoved(center)],
            );
        }
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Dark violet theme (selected)"));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Circle(circle)
                if circle.center == center && circle.radius == 19.0 && circle.stroke.width == 2.0
        )));
    }

    #[test]
    fn theme_controls_fit_below_channels_and_above_pending_apply_at_minimum_size() {
        for count in [0, 2, 100] {
            for theme in [Theme::LightViolet, Theme::DarkViolet] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                super::apply_theme(&ctx, theme);
                let mut app = settings_app(count);
                app.preferences.theme = theme;
                app.settings_selection.clear();
                app.active_job = Some(ActiveJob::Subscriptions);
                let size = Vec2::new(760.0, 624.0);
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                let heading = header_text(&output, "Theme");
                let mut previous = None;
                for (index, option) in Theme::ALL.into_iter().enumerate() {
                    let center = swatch_center(&output, option);
                    let rect = egui::Rect::from_center_size(center, Vec2::splat(44.0));
                    if let Some(previous) = previous {
                        let previous: egui::Rect = previous;
                        if index % 5 == 0 {
                            assert!(rect.top() >= previous.bottom());
                            assert_near(rect.left(), bounds.left());
                        } else {
                            assert!(rect.left() >= previous.right());
                            assert_near(rect.top(), previous.top());
                        }
                    }
                    assert!(rect.right() <= bounds.right());
                    assert!(rect.top() >= heading.pos.y + heading.galley.size().y);
                    assert!(rect.bottom() <= bounds.bottom());
                    previous = Some(rect);
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Path(path)
                            if path.fill == option.palette().accent && path.points.len() == 25
                    )));
                    if count > 0 {
                        assert!(rect.bottom() < header_text(&output, "Apply selection").pos.y);
                    }
                }
                if count > 0 {
                    let apply = header_text(&output, "Apply selection");
                    assert!(apply.pos.y + apply.galley.size().y <= bounds.bottom());
                    for label in ["Channel 0", "Channel 1"] {
                        assert!(settings_row_rect(&output, label).bottom() < heading.pos.y);
                    }
                }
            }
        }
    }

    #[test]
    fn zoomed_settings_keep_palettes_and_apply_reachable_by_pointer_and_keyboard() {
        for scale in [1.5, 2.0] {
            for count in [0, 100] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                ctx.set_zoom_factor(scale);
                let physical_size = Vec2::new(760.0, 624.0);
                let _ = settings_frame(&ctx, &mut settings_app(0), physical_size, vec![]);
                let size = physical_size / scale;
                let directory = synthetic_path("zoomed-settings").with_extension("");
                let mut app = settings_app(count);
                app.state_path = Some(directory.join("state.json"));
                app.settings_selection.clear();
                app.active_job = Some(ActiveJob::Subscriptions);
                let mut output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                assert_near(bounds.center().x, size.x / 2.0);
                assert_near(bounds.center().y, size.y / 2.0);
                for label in [
                    "Selected channels · click to remove",
                    "Available channels · click to add",
                    "⟳",
                ] {
                    let text = header_text(&output, label);
                    assert!(text.pos.x >= bounds.left());
                    assert!(text.pos.x + text.galley.size().x <= bounds.right());
                }
                for label in ["Channel 0", "Channel 1"].into_iter().take(count.min(2)) {
                    let row = settings_row_rect(&output, label);
                    assert_eq!(row.height(), 48.0);
                    assert!(row.bottom() <= bounds.bottom());
                }
                let scroll = |delta| {
                    vec![
                        egui::Event::PointerMoved(bounds.right_bottom() - Vec2::splat(4.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: Vec2::new(0.0, delta),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                };
                for _ in 0..10 {
                    output = settings_frame(&ctx, &mut app, size, scroll(-500.0));
                }
                for theme in Theme::ALL {
                    let center = swatch_center(&output, theme);
                    let rect = egui::Rect::from_center_size(center, Vec2::splat(44.0));
                    let clip = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle)
                                if circle.radius == 16.0 && circle.center == center =>
                            {
                                Some(shape.clip_rect)
                            }
                            _ => None,
                        })
                        .unwrap();
                    assert!(
                        clip.contains_rect(rect),
                        "{scale} {count} {theme:?}: {rect:?} in {clip:?}"
                    );
                    settings_click(&ctx, &mut app, center);
                    assert_eq!(app.preferences.theme, theme, "{scale} {count}");
                    assert!(app.settings_open);
                    output = settings_frame(&ctx, &mut app, size, vec![]);
                }
                for _ in 0..10 {
                    output = settings_frame(&ctx, &mut app, size, scroll(-500.0));
                }
                if count > 0 {
                    let apply = header_text(&output, "Apply selection");
                    assert!(
                        apply.pos.y + apply.galley.size().y <= bounds.bottom(),
                        "{scale} {count}: apply {:?}, initial bounds {bounds:?}, current bounds {:?}",
                        egui::Rect::from_min_size(apply.pos, apply.galley.size()),
                        settings_content_rect(&ctx),
                    );
                    let center = apply.pos + apply.galley.size() / 2.0;
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Rect(rect)
                            if rect.rect.contains(center) && shape.clip_rect.contains_rect(rect.rect)
                    )));
                }
                for _ in 0..10 {
                    settings_frame(&ctx, &mut app, size, scroll(500.0));
                }
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                let mut reached = HashSet::new();
                for _ in 0..count + 20 {
                    settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
                    for _ in 0..20 {
                        output = settings_frame(&ctx, &mut app, size, vec![]);
                    }
                    for theme in Theme::ALL {
                        if ctx.memory(|memory| memory.focused())
                            == Some(egui::Id::new(("theme", theme)))
                        {
                            let center = swatch_center(&output, theme);
                            let rect = egui::Rect::from_center_size(center, Vec2::splat(44.0));
                            assert!(
                                output.shapes.iter().any(|shape| matches!(
                                    &shape.shape, egui::Shape::Circle(circle)
                                        if circle.center == center && circle.radius == 21.0
                                            && shape.clip_rect.contains_rect(rect)
                                )),
                                "focused swatch clipped at {scale}: {theme:?}"
                            );
                            let key = if reached.len() % 2 == 0 {
                                egui::Key::Enter
                            } else {
                                egui::Key::Space
                            };
                            settings_frame(&ctx, &mut app, size, key_press(key));
                            assert_eq!(app.preferences.theme, theme);
                            reached.insert(theme);
                        }
                    }
                    if reached.len() == 10 {
                        break;
                    }
                }
                assert_eq!(reached.len(), 10, "{scale} {count}");
                if count > 0 {
                    let tabbed = settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
                    assert!(tabbed.platform_output.events.iter().any(|event| matches!(
                        event, egui::output::OutputEvent::FocusGained(info)
                            if info.label.as_deref() == Some("Apply selection")
                    )));
                    for _ in 0..20 {
                        output = settings_frame(&ctx, &mut app, size, vec![]);
                    }
                    let apply = header_text(&output, "Apply selection");
                    let center = apply.pos + apply.galley.size() / 2.0;
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Rect(rect)
                            if rect.rect.contains(center) && shape.clip_rect.contains_rect(rect.rect)
                    )));
                }
                fs::remove_dir_all(directory).unwrap();
            }
        }
    }

    #[test]
    fn representative_light_and_dark_ui_render_with_semantic_colors_and_ignore_os_theme() {
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        for theme in [Theme::LightBlue, Theme::DarkViolet] {
            super::apply_theme(&ctx, theme);
            let palette = theme.palette();
            let mut app = FeedlessApp::default();
            let video = synthetic_video("Theme test title");
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 760.0),
                    )),
                    system_theme: Some(if palette.dark {
                        egui::Theme::Light
                    } else {
                        egui::Theme::Dark
                    }),
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        brand(ui);
                        alert(ui, "Theme error", true);
                        alert(ui, "Theme notice", false);
                        primary_button(ui, "Theme primary");
                        secondary_button(ui, "Theme secondary");
                        video_card(ui, &video, None, &mut app.images, 260.0);
                    });
                },
            );
            let visuals = &ctx.style().visuals;
            assert_eq!(visuals.dark_mode, palette.dark);
            for (label, color) in [
                ("Feedless", visuals.text_color()),
                ("FEEDLESS", palette.accent),
                ("Theme error", visuals.error_fg_color),
                ("Theme notice", palette.accent),
                ("Theme primary", visuals.selection.stroke.color),
                ("Theme test title", visuals.text_color()),
            ] {
                assert_eq!(
                    header_text(&output, label).galley.job.sections[0]
                        .format
                        .color,
                    color
                );
            }
            assert_eq!(
                header_text(&output, "Theme secondary").fallback_color,
                visuals.widgets.inactive.text_color(),
            );
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill == palette.background
            )));
            assert_eq!(ctx.style().spacing.item_spacing, Vec2::splat(10.0));
        }
    }

    #[test]
    fn settings_layout_is_centered_bounded_and_scrolls_lists_independently() {
        for count in [0, 2, 100] {
            for size in [Vec2::new(760.0, 624.0), Vec2::new(1100.0, 760.0)] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                let mut app = settings_app(count);
                app.settings_selection.clear();
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                let title = header_text(&output, "Settings");
                assert_near(
                    title.pos.x + title.galley.mesh_bounds.center().x,
                    size.x / 2.0,
                );
                let selected = header_text(&output, "Selected channels · click to remove");
                let available = header_text(&output, "Available channels · click to add");
                assert!(selected.pos.x < size.x / 2.0 && available.pos.x > size.x / 2.0);
                assert_near(selected.pos.y, available.pos.y);
                let reload = header_text(&output, "⟳");
                assert!(reload.pos.x > available.pos.x + available.galley.size().x);
                assert_eq!(selected.galley.rows.len(), 1);
                assert_eq!(available.galley.rows.len(), 1);
                assert!(selected.pos.x + selected.galley.size().x < size.x / 2.0);
                assert!(reload.pos.x + reload.galley.size().x < bounds.right());
                assert!(ctx.fonts(|fonts| {
                    fonts.has_glyphs(&egui::FontId::proportional(22.0), "←⟳")
                }));
                assert!(!has_text(&output, "description must not be drawn"));
                assert!(!has_text(&output, "Filter channels…"));
                assert!(!has_text(&output, "← Back to feed"));
                if count == 0 {
                    assert!(!has_text(&output, "Apply selection"));
                    continue;
                }
                let apply = header_text(&output, "Apply selection");
                let apply_rect = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.fill == VIOLET => Some(rect.rect),
                        _ => None,
                    })
                    .expect("apply button");
                assert!(apply_rect.contains(apply.pos));
                assert_near(apply_rect.right(), bounds.right());
                assert!(apply_rect.bottom() <= bounds.bottom());
                for (index, label) in ["Channel 0", "Channel 1"].iter().enumerate() {
                    let row = settings_row_rect(&output, label);
                    assert_eq!(row.height(), 48.0);
                    assert_eq!(row.center().x < size.x / 2.0, index == 0);
                    assert!(row.top() > selected.pos.y);
                    assert!(row.bottom() < apply_rect.top());
                    let avatar = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle)
                                if circle.radius == 16.0 && row.contains(circle.center) =>
                            {
                                Some(circle)
                            }
                            _ => None,
                        })
                        .expect("channel initials");
                    assert!(avatar.center.x < header_text(&output, label).pos.x);
                }
                if count == 100 {
                    let right = header_text(&output, "Channel 1").pos;
                    let left = settings_row_rect(&output, "Channel 0").center();
                    let scrolled = settings_frame(
                        &ctx,
                        &mut app,
                        size,
                        vec![
                            egui::Event::PointerMoved(left),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: Vec2::new(0.0, -250.0),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    let settled = settings_frame(&ctx, &mut app, size, vec![]);
                    assert_eq!(header_text(&scrolled, "Channel 1").pos, right);
                    assert_eq!(header_text(&settled, "Channel 1").pos, right);
                    assert!(!has_text(&settled, "Channel 0"));
                }
            }
        }
    }

    #[test]
    fn settings_modal_keeps_feed_visible_and_blocks_background_input() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(1100.0, 760.0);
        let mut app = scrolling_app(100);
        app.error = Some("modal error".into());
        app.preference_error = Some("modal preference error".into());
        app.notice = Some("modal notice".into());
        app.open_settings();
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let feed = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(!feed.cards.is_empty());
        let popup = egui::containers::AreaState::load(&ctx, egui::Id::new("settings_popup"))
            .unwrap()
            .rect();
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(popup));
        assert_near(popup.center().x, size.x / 2.0);
        assert_near(popup.center().y, size.y / 2.0);
        let backdrop = output
            .shapes
            .iter()
            .position(|shape| {
                matches!(
                    &shape.shape, egui::Shape::Rect(rect)
                        if rect.fill == Color32::from_black_alpha(144)
                            && rect.rect == ctx.screen_rect()
                )
            })
            .expect("full-screen dim backdrop");
        assert!(output.shapes[..backdrop].iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.job.text == "video 0"
        )));
        for label in [
            "Settings",
            "modal error",
            "modal preference error",
            "modal notice",
        ] {
            let texts: Vec<_> = output
                .shapes
                .iter()
                .enumerate()
                .filter_map(|(index, shape)| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some((index, text)),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), 1, "{label}");
            assert!(texts[0].0 > backdrop);
            assert!(popup.contains_rect(egui::Rect::from_min_size(
                texts[0].1.pos,
                texts[0].1.galley.size()
            )));
        }
        let background = egui::pos2(40.0, 180.0);
        assert!(!popup.contains(background));
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        settings_click(&ctx, &mut app, background);
        let clicked = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(clicked
            .cards
            .iter()
            .any(|card| card.rect.contains(background)));
        assert!(clicked.cards.iter().all(|card| !card.clicked));
        assert_eq!(app.error.as_deref(), Some("modal error"));
        assert!(app.playing.is_none());
        settings_click(
            &ctx,
            &mut app,
            egui::pos2(size.x - 29.0, HEADER_HEIGHT / 2.0),
        );
        assert!(!app.profile_open);
        let (scroll_id, offset, _, _) = feed.scroll.unwrap();
        settings_frame(
            &ctx,
            &mut app,
            size,
            vec![
                egui::Event::PointerMoved(background),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -400.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(
            egui::scroll_area::State::load(&ctx, scroll_id)
                .unwrap()
                .offset
                .y,
            offset
        );
        let mut reached = HashSet::new();
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                assert!(!feed.cards.iter().any(|card| card.id == id));
                for theme in Theme::ALL {
                    if id == egui::Id::new(("theme", theme)) {
                        reached.insert(theme);
                    }
                }
            }
        }
        assert_eq!(reached.len(), 10);
        assert!(app.settings_open);
    }

    #[test]
    fn settings_rows_move_once_save_immediately_and_apply_only_net_changes() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(2);
        let path = synthetic_path("settings-selection");
        app.state_path = Some(path.clone());
        let owner = FeedOwnerHandle::new();
        let cancelled = owner.cancellation();
        app.feed_owner = Some(owner);
        app.active_job = Some(ActiveJob::Feed);
        app.videos.push(synthetic_video("old feed"));
        let original = app.settings_selection.clone();
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Apply selection"));
        let row = settings_row_rect(&output, "Channel 1");
        let output = settings_click(
            &ctx,
            &mut app,
            egui::pos2(row.right() - 12.0, row.center().y),
        );
        assert_eq!(app.selected_channels.len(), 2);
        assert!(has_text(&output, "Apply selection"));
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!app.busy());
        assert!(app.videos.is_empty());
        assert_eq!(
            load_state(&Some(path.clone()))
                .unwrap()
                .selected_channels
                .len(),
            2
        );
        app.open_settings();
        assert_eq!(app.settings_selection, original);
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(app.selected_channels.len(), 2);
        let row = settings_row_rect(&output, "Channel 1");
        assert!(row.center().x < size.x / 2.0);
        let output = settings_click(
            &ctx,
            &mut app,
            egui::pos2(row.left() + 24.0, row.center().y),
        );
        assert_eq!(app.selected_channels, original);
        assert!(!has_text(&output, "Apply selection"));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let row = settings_row_rect(&output, "Channel 0");
        let output = settings_click(&ctx, &mut app, row.center());
        let apply = header_text(&output, "Apply selection");
        settings_click(&ctx, &mut app, apply.pos + apply.galley.size() / 2.0);
        assert!(!app.settings_open);
        assert!(app.selected_channels.is_empty());
        assert!(load_state(&Some(path.clone()))
            .unwrap()
            .selected_channels
            .is_empty());
        assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
        app.open_settings();
        assert!(app.settings_selection.is_empty());
        app.notice = None;
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let back = header_text(&output, "←");
        settings_click(&ctx, &mut app, back.pos + back.galley.size() / 2.0);
        assert!(!app.settings_open);
        assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_snapshot_is_pruned_not_replaced_by_subscription_refresh() {
        let ctx = egui::Context::default();
        let mut app = settings_app(3);
        let original = app.settings_selection.clone();
        app.selected_channels.remove("channel-0");
        app.open_settings();
        assert_eq!(app.settings_selection, original);
        let (tx, rx) = mpsc::channel();
        app.event_rx = Some(rx);
        tx.send(Event::Subscriptions(Ok(app.subscriptions[..2].to_vec())))
            .unwrap();
        app.poll_events(&ctx);
        assert!(app.selected_channels.is_empty());
        assert_eq!(app.settings_selection, HashSet::from(["channel-0".into()]));
        tx.send(Event::Subscriptions(Ok(vec![]))).unwrap();
        app.poll_events(&ctx);
        assert_eq!(app.settings_selection, app.selected_channels);
        app.selected_channels.insert("new-channel".into());
        app.settings_open = false;
        app.open_settings();
        assert_eq!(app.settings_selection, app.selected_channels);
        tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
        app.poll_events(&ctx);
        assert!(app.settings_selection.is_empty());
    }

    #[test]
    fn settings_rows_support_keyboard_focus_and_retain_all_channel_avatars() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(2);
        let mut ids = Vec::new();
        for channel in &mut app.subscriptions {
            let url = format!("https://example.com/{}.png", channel.channel_id);
            let texture = ctx.load_texture(
                &url,
                egui::ColorImage::new([32, 32], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            ids.push(texture.id());
            app.images.insert_texture(&url, texture);
            channel.thumbnail_url = Some(url);
        }
        app.retain_images();
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        for (index, texture_id) in ids.iter().enumerate() {
            let row = settings_row_rect(&output, &format!("Channel {index}"));
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill_texture_id == *texture_id && row.contains_rect(rect.rect) && rect.rounding == egui::Rounding::same(16.0)
            )));
        }
        let id = egui::Id::new(("settings_channel", "channel-1"));
        ctx.memory_mut(|memory| memory.request_focus(id));
        let focused = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect) if rect.rect.height() == 48.0 && rect.stroke == Stroke::new(1.0_f32, VIOLET)
        )));
        let output = settings_frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.selected_channels.contains("channel-1"));
        assert!(output.platform_output.events.iter().any(|event| matches!(
            event, egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some("Move Channel 1 to selected channels") && info.typ == egui::WidgetType::Button
        )));
        settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
        for (channel, texture_id) in app.subscriptions.iter().zip(ids) {
            assert_eq!(
                app.images
                    .get(&ctx, channel.thumbnail_url.as_deref().unwrap())
                    .unwrap()
                    .id(),
                texture_id
            );
        }
    }

    #[test]
    fn settings_keyboard_reaches_and_moves_channels_below_both_viewports() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(100);
        let ids: HashMap<_, _> = app
            .subscriptions
            .iter()
            .map(|channel| {
                (
                    egui::Id::new(("settings_channel", &channel.channel_id)),
                    channel.title.clone(),
                )
            })
            .collect();
        let key = |key| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        settings_frame(&ctx, &mut app, size, vec![]);
        let mut reached = HashSet::new();
        for _ in 0..110 {
            settings_frame(&ctx, &mut app, size, key(egui::Key::Tab));
            settings_frame(&ctx, &mut app, size, vec![]);
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            if let Some(title) = ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ids.get(&id))
            {
                reached.insert(title.clone());
                let row = settings_row_rect(&output, title);
                assert!(row.top() >= HEADER_HEIGHT);
                assert!(row.bottom() <= size.y);
                if reached.len() == ids.len() {
                    break;
                }
            }
        }
        assert_eq!(reached.len(), ids.len(), "reached={reached:?}");
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(egui::Id::new(("settings_channel", "channel-99"))),
        );
        settings_frame(&ctx, &mut app, size, key(egui::Key::Enter));
        assert!(app.selected_channels.contains("channel-99"));
        assert_eq!(app.selected_channels.len(), 51);
    }

    #[test]
    fn settings_refresh_is_disabled_while_busy_or_without_oauth_client() {
        for (busy, client) in [(true, true), (false, false)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = settings_app(0);
            app.active_job = busy.then_some(ActiveJob::Subscriptions);
            if client {
                app.client = Some(OAuthClient {
                    client_id: "synthetic".into(),
                    client_secret: "synthetic".into(),
                });
            }
            let output = settings_frame(&ctx, &mut app, Vec2::new(760.0, 624.0), vec![]);
            let reload = header_text(&output, "⟳");
            settings_click(&ctx, &mut app, reload.pos + reload.galley.size() / 2.0);
            assert_eq!(app.busy(), busy);
            assert!(app.event_rx.is_none());
            assert!(app.error.is_none());
        }
    }

    #[test]
    fn settings_and_logout_clear_player_state() {
        let mut app = FeedlessApp {
            playing: Some(synthetic_video("example")),
            player_bounds: Some(egui::Rect::EVERYTHING),
            ..Default::default()
        };
        app.open_settings();
        assert!(app.settings_open);
        assert!(app.playing.is_none());
        assert!(app.player_bounds.is_none());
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
    fn placeholder_client_is_rejected() {
        let placeholder = r#"{
          "installed": {
            "client_id": "YOUR_CLIENT_ID.apps.googleusercontent.com",
            "client_secret": "YOUR_CLIENT_SECRET"
          }
        }"#;
        let error = parse_client(placeholder).expect_err("placeholder must not be accepted");
        assert!(error.to_string().contains("Replace the placeholder"));
    }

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

    #[test]
    fn client_loader_reads_a_valid_synthetic_file() {
        let path = synthetic_path("valid");
        fs::write(
            &path,
            r#"{
                "installed": {
                    "client_id": "test.apps.googleusercontent.com",
                    "client_secret": "test-secret"
                }
            }"#,
        )
        .expect("write synthetic client");

        let client = load_client(&path).expect("valid client loads");
        assert_eq!(client.client_id, "test.apps.googleusercontent.com");
        assert_eq!(client.client_secret, "test-secret");
        fs::remove_file(path).expect("remove synthetic client");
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
        app.restore_sign_in(Err(anyhow!("synthetic credential error")), &path);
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
            &path,
        );
        assert_eq!(app.client.as_ref().unwrap().client_id, "saved-client");
        assert_eq!(app.session.as_ref().unwrap().refresh_token, "saved-refresh");
        assert_eq!(app.screen, Screen::Feed);
        assert!(app.error.is_none());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn client_loader_reports_a_missing_path() {
        let path = synthetic_path("missing");
        let error = load_client(&path).expect_err("missing client must fail");
        let message = error.to_string();
        assert!(message.contains(path.to_string_lossy().as_ref()));
    }

    #[test]
    fn client_loader_reports_invalid_json_without_content() {
        let path = synthetic_path("invalid");
        let secret = "synthetic-secret-that-must-not-leak";
        fs::write(
            &path,
            format!(r#"{{"installed":{{"client_secret":"{secret}"}}"#),
        )
        .expect("write synthetic client");

        let error = load_client(&path).expect_err("invalid client must fail");
        let message = error.to_string();
        assert!(message.contains(path.to_string_lossy().as_ref()));
        assert!(!message.contains(secret));
        fs::remove_file(path).expect("remove synthetic client");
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

    #[test]
    fn callback_requires_the_expected_path() {
        let callback = parse_callback("GET /oauth2callback?state=abc&code=xyz HTTP/1.1")
            .expect("valid callback");
        assert_eq!(callback.state.as_deref(), Some("abc"));
        assert_eq!(callback.code.as_deref(), Some("xyz"));
        assert!(parse_callback("GET /favicon.ico HTTP/1.1").is_err());
    }

    #[test]
    fn feed_state_only_persists_channel_ids() {
        let state = LocalState {
            selected_channels: vec!["channel-a".into()],
            subscriptions: Some(vec![Subscription {
                channel_id: "channel-a".into(),
                title: "Channel".into(),
                description: String::new(),
                thumbnail_url: None,
            }]),
            profile: Some(Profile::default()),
            videos: vec![synthetic_video("cached")],
        };
        let json = serde_json::to_string(&state).expect("state serializes");
        assert!(json.contains("channel-a"));
        assert!(!json.contains("refresh_token"));
        assert!(!json.contains("client_secret"));
        let restored: LocalState = serde_json::from_str(&json).expect("cache restores");
        assert_eq!(restored.subscriptions.unwrap().len(), 1);
        assert_eq!(restored.videos.len(), 1);
    }

    #[test]
    fn videos_are_sorted_newest_first_with_a_stable_tie_breaker() {
        let time = |value| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        let mut videos = vec![
            Video {
                video_id: "z".into(),
                channel_id: "channel".into(),
                title: "older".into(),
                channel_title: "channel".into(),
                published_at: time("2024-01-01T00:00:00Z"),
                thumbnail_url: None,
                duration: None,
                view_count: None,
            },
            Video {
                video_id: "a".into(),
                channel_id: "channel".into(),
                title: "newer".into(),
                channel_title: "channel".into(),
                published_at: time("2024-02-01T00:00:00Z"),
                thumbnail_url: None,
                duration: None,
                view_count: None,
            },
        ];
        sort_videos(&mut videos);
        assert_eq!(videos[0].video_id, "a");
        assert_eq!(videos[1].video_id, "z");
    }
}
