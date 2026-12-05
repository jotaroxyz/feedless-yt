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
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use url::Url;

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OAuthClient {
    client_id: String,
    client_secret: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct LocalState {
    selected_channels: Vec<String>,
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
    title: String,
    channel_title: String,
    published_at: DateTime<Utc>,
    thumbnail_url: Option<String>,
}

#[derive(Debug)]
enum Event {
    LoggedIn(Result<(Session, String), String>),
    Subscriptions(Result<Vec<Subscription>, String>),
    Feed(Result<(Vec<Video>, Vec<String>), String>),
    LoggedOut(Result<(), String>),
}

#[derive(Default)]
struct FeedlessApp {
    client: Option<OAuthClient>,
    session: Option<Session>,
    display_name: String,
    subscriptions: Vec<Subscription>,
    selected_channels: HashSet<String>,
    videos: Vec<Video>,
    event_rx: Option<Receiver<Event>>,
    screen: Screen,
    error: Option<String>,
    notice: Option<String>,
    profile_open: bool,
    settings_open: bool,
    channel_filter: String,
    busy: bool,
    state_path: Option<PathBuf>,
    cleanup_pending: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Screen {
    #[default]
    Login,
    Feed,
}

impl FeedlessApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let mut app = Self {
            screen: Screen::Login,
            ..Default::default()
        };
        let path = state_path();
        app.state_path = path.clone();
        if let Ok(state) = load_state(&path) {
            app.selected_channels = state.selected_channels.into_iter().collect();
        }
        let client_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("google_secret.json");
        match load_client(&client_path) {
            Ok(client) => {
                app.client = Some(client.clone());
                match load_credentials() {
                    Ok(Some(credentials)) if !credentials.refresh_token.is_empty() => {
                        app.busy = true;
                        let (tx, rx) = mpsc::channel();
                        app.event_rx = Some(rx);
                        spawn_refresh(client, credentials.refresh_token, tx);
                    }
                    Ok(Some(_)) | Ok(None) => {}
                    Err(error) => {
                        app.error = Some(format!("Could not read saved sign-in: {error}"))
                    }
                }
            }
            Err(error) => app.error = Some(error.to_string()),
        }
        app
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.event_rx else { return };
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        let had_events = !events.is_empty();
        for event in events {
            self.busy = false;
            match event {
                Event::LoggedIn(result) => match result {
                    Ok((session, name)) => {
                        self.display_name = name;
                        self.session = Some(session);
                        self.screen = Screen::Feed;
                        self.notice = Some("Connected to YouTube. Loading subscriptions…".into());
                        self.error = None;
                        self.load_subscriptions(ctx);
                    }
                    Err(message) => self.error = Some(message),
                },
                Event::Subscriptions(result) => match result {
                    Ok(items) => {
                        self.subscriptions = items;
                        self.selected_channels.retain(|id| {
                            self.subscriptions.iter().any(|item| &item.channel_id == id)
                        });
                        self.notice = Some(format!(
                            "{} subscribed channel{} available",
                            self.subscriptions.len(),
                            if self.subscriptions.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        ));
                        self.error = None;
                        if !self.selected_channels.is_empty() {
                            self.load_feed(ctx);
                        }
                    }
                    Err(message) => self.error = Some(message),
                },
                Event::Feed(result) => match result {
                    Ok((items, selected)) => {
                        let current: HashSet<String> =
                            self.selected_channels.iter().cloned().collect();
                        let requested: HashSet<String> = selected.into_iter().collect();
                        if current == requested {
                            self.videos = items;
                            self.notice = Some(format!("{} videos loaded", self.videos.len()));
                            self.error = None;
                        } else {
                            self.load_feed(ctx);
                        }
                    }
                    Err(message) => self.error = Some(message),
                },
                Event::LoggedOut(result) => {
                    self.session = None;
                    self.subscriptions.clear();
                    self.selected_channels.clear();
                    self.videos.clear();
                    self.display_name.clear();
                    self.screen = Screen::Login;
                    self.settings_open = false;
                    self.profile_open = false;
                    self.cleanup_pending = result.is_err();
                    match result {
                        Ok(()) => {
                            self.notice = Some("Signed out and cleared local app data.".into())
                        }
                        Err(message) => self.error = Some(message),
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
            self.error = Some("OAuth client configuration is unavailable.".into());
            return;
        };
        if self.busy {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.busy = true;
        self.error = None;
        self.notice = Some("Opening Google sign-in in your browser…".into());
        let selected = self.selected_channels.iter().cloned().collect();
        spawn_login(client, selected, tx);
    }

    fn load_subscriptions(&mut self, ctx: &egui::Context) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error = Some("OAuth client is unavailable. Please sign in again.".into());
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.busy = true;
        spawn_subscriptions(client, session, tx, ctx.clone());
    }

    fn load_feed(&mut self, ctx: &egui::Context) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        let selected: Vec<String> = self.selected_channels.iter().cloned().collect();
        if selected.is_empty() {
            self.videos.clear();
            self.notice = Some("Choose channels in Settings to build your feed.".into());
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error = Some("OAuth client is unavailable. Please sign in again.".into());
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.busy = true;
        spawn_feed(client, session, selected, tx, ctx.clone());
    }

    fn save_selection(&mut self) {
        let state = LocalState {
            selected_channels: self.selected_channels.iter().cloned().collect(),
        };
        if let Some(path) = &self.state_path {
            if let Err(error) = save_state(path, &state) {
                self.error = Some(format!("Could not save channel selection: {error}"));
            }
        }
    }

    fn logout(&mut self) {
        if self.busy {
            return;
        }
        let refresh = self
            .session
            .as_ref()
            .map(|session| session.refresh_token.clone());
        self.start_logout(refresh);
    }

    fn start_logout(&mut self, refresh: Option<String>) {
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.busy = true;
        self.error = None;
        self.notice = Some("Signing out and clearing local data…".into());
        spawn_logout(refresh, self.state_path.clone().unwrap_or_default(), tx);
    }
}

impl eframe::App for FeedlessApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(error) = self.error.clone() {
                alert(ui, &error, true);
            }
            if let Some(notice) = self.notice.clone() {
                alert(ui, &notice, false);
            }
            match self.screen {
                Screen::Login => self.login_view(ui),
                Screen::Feed => self.feed_view(ui, ctx),
            }
        });
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl FeedlessApp {
    fn login_view(&mut self, ui: &mut egui::Ui) {
        top_bar(ui, "Feedless", None);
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
            if self.busy {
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
            if self.cleanup_pending && secondary_button(ui, "Retry clearing saved data") {
                self.cleanup_pending = false;
                self.start_logout(None);
            }
        });
    }

    fn feed_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        top_bar(ui, "Your feed", Some(self));
        if self.settings_open {
            self.settings_view(ui, ctx);
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} videos", self.videos.len())).weak());
            if secondary_button(ui, "Refresh") && !self.busy {
                self.load_feed(ctx);
            }
        });
        if self.selected_channels.is_empty() {
            empty_state(
                ui,
                "Choose channels to shape your feed.",
                "Open Settings from your profile to get started.",
            );
            return;
        }
        if self.busy && self.videos.is_empty() {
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
                "Try refreshing or select another channel.",
            );
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(12.0);
            let available = ui.available_width();
            let columns = ((available / 280.0).floor() as usize).clamp(1, 4);
            egui::Grid::new("video_grid")
                .num_columns(columns)
                .spacing(Vec2::new(16.0, 18.0))
                .show(ui, |ui| {
                    for (index, video) in self.videos.clone().into_iter().enumerate() {
                        video_card(ui, &video);
                        if (index + 1) % columns == 0 {
                            ui.end_row();
                        }
                    }
                });
        });
    }

    fn settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            if secondary_button(ui, "← Back to feed") {
                self.save_selection();
                self.settings_open = false;
                self.load_feed(ctx);
            }
            ui.label(RichText::new("Channel settings").size(22.0).strong());
        });
        ui.add_space(12.0);
        ui.label("Select the subscribed channels that should appear in your feed.");
        ui.add_space(8.0);
        ui.add(egui::TextEdit::singleline(&mut self.channel_filter).hint_text("Filter channels…"));
        ui.add_space(10.0);
        if self.subscriptions.is_empty() && !self.busy {
            if secondary_button(ui, "Retry subscriptions") {
                self.load_subscriptions(ctx);
            }
            ui.add_space(8.0);
        }
        egui::ScrollArea::vertical()
            .max_height(480.0)
            .show(ui, |ui| {
                for channel in self.subscriptions.clone() {
                    if !self.channel_filter.trim().is_empty()
                        && !channel
                            .title
                            .to_lowercase()
                            .contains(&self.channel_filter.to_lowercase())
                    {
                        continue;
                    }
                    let mut checked = self.selected_channels.contains(&channel.channel_id);
                    if ui.checkbox(&mut checked, &channel.title).changed() {
                        if checked {
                            self.selected_channels.insert(channel.channel_id.clone());
                        } else {
                            self.selected_channels.remove(&channel.channel_id);
                        }
                        self.save_selection();
                    }
                    ui.label(RichText::new(&channel.description).small().weak());
                    ui.separator();
                }
            });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if primary_button(ui, "Apply selection") {
                self.save_selection();
                self.settings_open = false;
                self.load_feed(ctx);
            }
            ui.label(RichText::new(format!("{} selected", self.selected_channels.len())).weak());
        });
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.visuals = egui::Visuals {
        dark_mode: true,
        window_rounding: egui::Rounding::same(14.0),
        panel_fill: Color32::from_rgb(24, 23, 30),
        window_fill: Color32::from_rgb(29, 27, 37),
        extreme_bg_color: Color32::from_rgb(16, 15, 21),
        faint_bg_color: Color32::from_rgb(39, 36, 48),
        code_bg_color: Color32::from_rgb(29, 27, 37),
        selection: egui::style::Selection {
            bg_fill: Color32::from_rgb(91, 65, 150),
            stroke: Stroke::new(1.0_f32, Color32::from_rgb(218, 198, 255)),
        },
        ..egui::Visuals::dark()
    };
    ctx.set_style(style);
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
            .color(Color32::from_rgb(184, 145, 255))
            .strong(),
    );
}

fn top_bar(ui: &mut egui::Ui, title: &str, app: Option<&mut FeedlessApp>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(24.0).strong());
        if let Some(app) = app {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.profile_open {
                    if secondary_button(ui, "Close") {
                        app.profile_open = false;
                    }
                    if secondary_button(ui, "Log out") {
                        app.logout();
                    }
                    if secondary_button(ui, "Settings") {
                        app.profile_open = false;
                        app.settings_open = true;
                    }
                } else if secondary_button(ui, &format!("{} ▾", app.display_name)) {
                    app.profile_open = true;
                }
            });
        }
    });
    ui.separator();
}

fn alert(ui: &mut egui::Ui, message: &str, error: bool) {
    let color = if error {
        Color32::from_rgb(255, 150, 158)
    } else {
        Color32::from_rgb(194, 174, 255)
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
    ui.add_sized(
        [220.0, 40.0],
        egui::Button::new(RichText::new(label).strong()).fill(Color32::from_rgb(100, 72, 165)),
    )
    .clicked()
}

fn secondary_button(ui: &mut egui::Ui, label: &str) -> bool {
    ui.button(RichText::new(label).color(Color32::from_rgb(218, 198, 255)))
        .clicked()
}

fn video_card(ui: &mut egui::Ui, video: &Video) {
    ui.vertical(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(260.0, 146.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 10.0, Color32::from_rgb(45, 38, 62));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "▶",
            egui::FontId::proportional(34.0),
            Color32::from_rgb(200, 170, 255),
        );
        if ui.link(RichText::new(&video.title).strong()).clicked() {
            let _ = webbrowser::open(&format!(
                "https://www.youtube.com/watch?v={}",
                video.video_id
            ));
        }
        ui.label(
            RichText::new(&video.channel_title)
                .small()
                .color(Color32::from_rgb(190, 178, 213)),
        );
        ui.label(
            RichText::new(video.published_at.format("%b %-d, %Y").to_string())
                .small()
                .weak(),
        );
    });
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

fn save_state(path: &Path, state: &LocalState) -> Result<()> {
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

fn spawn_login(client: OAuthClient, selected_channels: Vec<String>, tx: Sender<Event>) {
    thread::spawn(move || {
        let result = login_flow(&client).and_then(|(session, name)| {
            save_credentials(&Credentials {
                client,
                refresh_token: session.refresh_token.clone(),
            })?;
            save_state(
                state_path().as_deref().unwrap_or_else(|| Path::new("")),
                &LocalState { selected_channels },
            )?;
            Ok((session, name))
        });
        let _ = tx.send(Event::LoggedIn(result.map_err(|error| error.to_string())));
    });
}

fn spawn_refresh(client: OAuthClient, refresh_token: String, tx: Sender<Event>) {
    thread::spawn(move || {
        let result = refresh_access_token(&client, &refresh_token)
            .map(|_| (Session { refresh_token }, "YouTube".to_owned()));
        let _ = tx.send(Event::LoggedIn(result.map_err(|error| error.to_string())));
    });
}

fn spawn_subscriptions(
    client: OAuthClient,
    session: Session,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let result = refresh_access_token(&client, &session.refresh_token)
            .and_then(|access| fetch_subscriptions(&access));
        let _ = tx.send(Event::Subscriptions(
            result.map_err(|error| error.to_string()),
        ));
        ctx.request_repaint();
    });
}

fn spawn_feed(
    client: OAuthClient,
    session: Session,
    selected: Vec<String>,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        let requested = selected.clone();
        let result = refresh_access_token(&client, &session.refresh_token)
            .and_then(|access| fetch_feed(&access, &selected))
            .map(|items| (items, requested));
        let _ = tx.send(Event::Feed(result.map_err(|error| error.to_string())));
        ctx.request_repaint();
    });
}

fn spawn_logout(refresh_token: Option<String>, state_path: PathBuf, tx: Sender<Event>) {
    thread::spawn(move || {
        let mut revoke_error = None;
        if let Some(token) = refresh_token {
            let client = Client::builder().timeout(Duration::from_secs(15)).build();
            match client {
                Ok(client) => {
                    let response = client
                        .post("https://oauth2.googleapis.com/revoke")
                        .form(&[("token", token)])
                        .send();
                    if let Err(error) = response.and_then(|response| response.error_for_status()) {
                        revoke_error = Some(format!(
                            "Local data was cleared, but Google revocation failed: {error}"
                        ));
                    }
                }
                Err(error) => {
                    revoke_error = Some(format!(
                        "Local data was cleared, but Google revocation failed: {error}"
                    ))
                }
            }
        }
        let delete_result = if state_path.exists() {
            fs::remove_file(&state_path)
        } else {
            Ok(())
        };
        let credential_result = delete_credentials();
        let result = match (delete_result, credential_result, revoke_error) {
            (Err(error), _, _) => Err(format!("Could not clear local app data: {error}")),
            (_, Err(error), _) => Err(format!("Could not clear saved sign-in: {error}")),
            (Ok(()), Ok(()), Some(message)) => Err(message),
            (Ok(()), Ok(()), None) => Ok(()),
        };
        let _ = tx.send(Event::LoggedOut(result));
    });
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
    let name = fetch_profile(&token.access_token).unwrap_or_else(|_| "YouTube".into());
    Ok((
        Session {
            refresh_token: token.refresh_token.unwrap_or_default(),
        },
        name,
    ))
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
    refresh_token: Option<String>,
}

fn refresh_access_token(client_config: &OAuthClient, refresh_token: &str) -> Result<String> {
    let token = Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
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
    Ok(token.access_token)
}

fn auth_get(
    access_token: &str,
    endpoint: &str,
    params: &[(&str, String)],
) -> Result<serde_json::Value> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get(endpoint)
        .bearer_auth(access_token)
        .query(params)
        .send()?
        .error_for_status()?
        .json()?)
}

fn fetch_profile(access_token: &str) -> Result<String> {
    let data = auth_get(
        access_token,
        "https://www.googleapis.com/youtube/v3/channels",
        &[("part", "snippet".into()), ("mine", "true".into())],
    )?;
    Ok(data["items"][0]["snippet"]["title"]
        .as_str()
        .unwrap_or("YouTube")
        .to_owned())
}

fn fetch_subscriptions(access_token: &str) -> Result<Vec<Subscription>> {
    let mut result = Vec::new();
    let mut page: Option<String> = None;
    loop {
        let mut params = vec![
            ("part", "snippet,contentDetails".into()),
            ("mine", "true".into()),
            ("maxResults", "50".into()),
        ];
        if let Some(token) = &page {
            params.push(("pageToken", token.clone()));
        }
        let data = auth_get(
            access_token,
            "https://www.googleapis.com/youtube/v3/subscriptions",
            &params,
        )?;
        if let Some(items) = data["items"].as_array() {
            for item in items {
                let id = item["snippet"]["resourceId"]["channelId"]
                    .as_str()
                    .or(item["contentDetails"]["channelId"].as_str());
                if let Some(channel_id) = id {
                    result.push(Subscription {
                        channel_id: channel_id.to_owned(),
                        title: item["snippet"]["title"]
                            .as_str()
                            .unwrap_or("Untitled channel")
                            .to_owned(),
                        description: item["snippet"]["description"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned(),
                        thumbnail_url: item["snippet"]["thumbnails"]["default"]["url"]
                            .as_str()
                            .map(str::to_owned),
                    });
                }
            }
        }
        let next = data["nextPageToken"].as_str().map(str::to_owned);
        if next.is_none() || next == page {
            break;
        }
        page = next;
    }
    Ok(result)
}

fn fetch_feed(access_token: &str, selected: &[String]) -> Result<Vec<Video>> {
    let mut uploads = HashMap::new();
    for chunk in selected.chunks(50) {
        let data = auth_get(
            access_token,
            "https://www.googleapis.com/youtube/v3/channels",
            &[
                ("part", "contentDetails".into()),
                ("id", chunk.join(",")),
                ("maxResults", "50".into()),
            ],
        )?;
        if let Some(items) = data["items"].as_array() {
            for item in items {
                if let (Some(channel_id), Some(playlist_id)) = (
                    item["id"].as_str(),
                    item["contentDetails"]["relatedPlaylists"]["uploads"].as_str(),
                ) {
                    uploads.insert(channel_id.to_owned(), playlist_id.to_owned());
                }
            }
        }
    }
    let mut videos = HashMap::new();
    for playlist_id in uploads.values() {
        let mut page: Option<String> = None;
        loop {
            let mut params = vec![
                ("part", "snippet,contentDetails".into()),
                ("playlistId", playlist_id.clone()),
                ("maxResults", "50".into()),
            ];
            if let Some(token) = &page {
                params.push(("pageToken", token.clone()));
            }
            let data = auth_get(
                access_token,
                "https://www.googleapis.com/youtube/v3/playlistItems",
                &params,
            )?;
            if let Some(items) = data["items"].as_array() {
                for item in items {
                    let id = item["contentDetails"]["videoId"].as_str();
                    let published = item["contentDetails"]["videoPublishedAt"]
                        .as_str()
                        .or(item["snippet"]["publishedAt"].as_str());
                    if let (Some(video_id), Some(published_at)) = (id, published) {
                        if let Ok(parsed) = DateTime::parse_from_rfc3339(published_at) {
                            videos.insert(
                                video_id.to_owned(),
                                Video {
                                    video_id: video_id.to_owned(),
                                    title: item["snippet"]["title"]
                                        .as_str()
                                        .unwrap_or("Untitled video")
                                        .to_owned(),
                                    channel_title: item["snippet"]["channelTitle"]
                                        .as_str()
                                        .unwrap_or("YouTube")
                                        .to_owned(),
                                    published_at: parsed.with_timezone(&Utc),
                                    thumbnail_url: item["snippet"]["thumbnails"]["medium"]["url"]
                                        .as_str()
                                        .map(str::to_owned),
                                },
                            );
                        }
                    }
                }
            }
            let next = data["nextPageToken"].as_str().map(str::to_owned);
            if next.is_none() || next == page {
                break;
            }
            page = next;
        }
    }
    let mut items: Vec<Video> = videos.into_values().collect();
    sort_videos(&mut items);
    Ok(items)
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
            .with_min_inner_size([760.0, 560.0])
            .with_title("Feedless"),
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
        tx.send(Event::LoggedOut(Ok(())))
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
        };
        let json = serde_json::to_string(&state).expect("state serializes");
        assert!(json.contains("channel-a"));
        assert!(!json.contains("refresh_token"));
        assert!(!json.contains("client_secret"));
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
                title: "older".into(),
                channel_title: "channel".into(),
                published_at: time("2024-01-01T00:00:00Z"),
                thumbnail_url: None,
            },
            Video {
                video_id: "a".into(),
                title: "newer".into(),
                channel_title: "channel".into(),
                published_at: time("2024-02-01T00:00:00Z"),
                thumbnail_url: None,
            },
        ];
        sort_videos(&mut videos);
        assert_eq!(videos[0].video_id, "a");
        assert_eq!(videos[1].video_id, "z");
    }
}
