use super::format::video_thumbnail_url;
use super::{spawn_worker, text, ActiveJob, CancelToken, Event, FeedlessApp, Status};
use crate::{
    data::model::{merge_video_metadata, same_selection, Video, VideoMetadata},
    feed::{
        auth::{session_access, OAuthClient, Session},
        rss,
        youtube::fetch_video_metadata,
        FeedError,
    },
    platform::logging,
};
use anyhow::Result;
use eframe::egui;
use reqwest::blocking::Client;
use std::{
    borrow::Cow,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc, Mutex,
    },
};

impl FeedlessApp {
    pub(super) fn owns_feed(&self, owner: &Arc<AtomicBool>) -> bool {
        self.work.owns_feed(owner)
    }

    pub(super) fn cancel_feed(&mut self) {
        self.work.cancel_feed();
    }

    pub(super) fn handle_feed(
        &mut self,
        owner: &Arc<AtomicBool>,
        result: Result<(rss::FeedResult, Vec<String>), String>,
        ctx: &egui::Context,
    ) {
        if !self.owns_feed(owner) {
            return;
        }
        self.work.finish(ActiveJob::Feed);
        match result {
            Ok((mut feed, selected))
                if same_selection(&self.workspace.selected_channels, &selected) =>
            {
                if feed.successful_channels == 0 && !selected.is_empty() {
                    logging::debug(format!(
                        "feed refresh failed for {} selected channel(s); keeping the previous feed",
                        selected.len()
                    ));
                    self.set_status(
                        Status::Notice,
                        "Couldn't refresh any channel. Showing the videos already loaded.",
                    );
                } else {
                    merge_video_metadata(
                        &mut feed.videos,
                        self.workspace
                            .videos
                            .iter()
                            .map(|video| VideoMetadata {
                                video_id: video.video_id.clone(),
                                duration: video.duration,
                                view_count: video.view_count,
                            })
                            .collect(),
                    );
                    self.workspace.videos = feed.videos;
                    self.retain_images();
                    if feed.failed_channels == 0 {
                        self.notice = None;
                    } else {
                        self.set_status(
                            Status::Notice,
                            format!(
                                "{} channel{} couldn't be refreshed.",
                                feed.failed_channels,
                                if feed.failed_channels == 1 { "" } else { "s" }
                            ),
                        );
                    }
                    self.error = None;
                    self.persist_cache();
                }
            }
            Ok(_) => self.load_feed(ctx),
            Err(message) => self.set_status(Status::Error, message),
        }
    }

    pub(super) fn handle_enriched(
        &mut self,
        owner: &Arc<AtomicBool>,
        selected: &[String],
        videos: Vec<VideoMetadata>,
    ) {
        if !self.owns_feed(owner) || !same_selection(&self.workspace.selected_channels, selected) {
            return;
        }
        merge_video_metadata(&mut self.workspace.videos, videos);
        self.persist_cache();
    }

    pub(super) fn load_feed(&mut self, ctx: &egui::Context) {
        if self.work.active == Some(ActiveJob::Subscriptions) {
            self.work.demand_feed_refresh();
            return;
        }
        if self.busy() {
            return;
        }
        let mut selected: Vec<String> = self.workspace.selected_channels.iter().cloned().collect();
        selected.sort();
        if selected.is_empty() {
            self.cancel_feed();
            self.workspace.videos.clear();
            self.retain_images();
            self.notice = None;
            self.persist_cache();
            return;
        }
        self.cancel_feed();
        let cancel = CancelToken::new();
        let cancellation = cancel.shared();
        let tx = self.work.begin_feed(cancel);
        logging::debug(format!(
            "refreshing the feed for {} channel(s)",
            selected.len()
        ));
        spawn_feed(
            self.workspace.client.clone(),
            self.workspace.session.clone(),
            selected,
            cancellation,
            self.metadata_gate.clone(),
            tx,
            ctx.clone(),
        );
    }

    pub(super) fn save_selection(&mut self) {
        self.persist_cache();
    }

    pub(super) fn move_settings_channel(&mut self, channel_id: String, selected: bool) {
        if selected {
            self.workspace.selected_channels.remove(&channel_id);
        } else {
            self.workspace.selected_channels.insert(channel_id);
        }
        self.cancel_feed();
        self.work.demand_feed_refresh_if(ActiveJob::Subscriptions);
        self.workspace.videos.clear();
        self.retain_images();
        self.save_selection();
    }

    pub(super) fn close_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        self.save_selection();
        self.work.demand_feed_refresh_if(ActiveJob::Login);
        self.load_feed(ctx);
    }

    pub(super) fn retain_images(&mut self) {
        self.images.retain(
            self.workspace
                .videos
                .iter()
                .chain(self.workspace.watch_history.iter())
                .filter_map(video_thumbnail_url)
                .map(Cow::into_owned)
                .chain(
                    self.workspace
                        .subscriptions
                        .iter()
                        .filter_map(|channel| channel.thumbnail_url.clone()),
                )
                .chain(self.workspace.profile.photo_url.clone()),
        );
    }

    pub(super) fn open_settings(&mut self, ctx: &egui::Context) {
        if self.settings_open || self.work.active == Some(ActiveJob::Logout) {
            return;
        }
        self.profile_open = false;
        self.settings_open = true;
        if self.workspace.client.is_none()
            || matches!(
                self.work.active,
                Some(ActiveJob::Login | ActiveJob::Subscriptions)
            )
        {
            return;
        }
        let refresh = self.work.active == Some(ActiveJob::Feed);
        self.cancel_feed();
        if self.workspace.session.is_some() {
            self.load_subscriptions(ctx);
        } else {
            self.login(ctx);
        }
        if refresh {
            self.work.demand_feed_refresh();
        }
    }
}

pub(super) fn spawn_feed(
    client_config: Option<OAuthClient>,
    session: Option<Session>,
    selected: Vec<String>,
    cancellation: Arc<AtomicBool>,
    metadata_gate: Arc<Mutex<()>>,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    let repaint = ctx.clone();
    spawn_worker(&ctx, move || {
        let requested = selected.clone();
        let client = rss::feed_client();
        let result = client
            .as_ref()
            .map(|client| rss::fetch_feed(client, &selected, &cancellation))
            .map_err(text::feed);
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
        repaint.request_repaint();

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
            repaint.request_repaint();
        }
    });
}

pub(super) fn run_metadata_operation(
    videos: &[Video],
    cancelled: &AtomicBool,
    gate: &Mutex<()>,
    access: impl FnOnce() -> Result<String, FeedError>,
    fetch: impl FnOnce(&str, &[Video], &AtomicBool) -> Result<Vec<VideoMetadata>, FeedError>,
) -> Result<Vec<VideoMetadata>, String> {
    if videos.is_empty() {
        return Ok(Vec::new());
    }
    let _guard = gate
        .lock()
        .map_err(|_| "metadata operation gate unavailable".to_owned())?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("metadata operation cancelled".to_owned());
    }
    let access = access().map_err(|error| text::feed(&error))?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("metadata operation cancelled".to_owned());
    }
    let metadata = fetch(&access, videos, cancelled).map_err(|error| text::feed(&error))?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("metadata operation cancelled".to_owned());
    }
    Ok(metadata)
}

pub(super) fn data_api_client() -> Result<Client, FeedError> {
    Ok(crate::platform::net::http_client(
        crate::platform::net::HttpPreset::DataApi,
    )?)
}
