//! feed selection, launch, and cancellation.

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
        mpsc::{self, Sender},
        Arc, Mutex,
    },
};

impl FeedlessApp {
    /// a feed reply is accepted only from the refresh that is still current
    /// and not cancelled.
    pub(super) fn owns_feed(&self, owner: &Arc<AtomicBool>) -> bool {
        self.feed_cancel
            .as_ref()
            .is_some_and(|current| current.shares(owner))
            && !owner.load(Ordering::Relaxed)
    }

    pub(super) fn cancel_feed(&mut self) {
        self.feed_cancel = None;
        if self.active_job == Some(ActiveJob::Feed) {
            self.active_job = None;
        }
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
        if self.active_job == Some(ActiveJob::Feed) {
            self.active_job = None;
        }
        match result {
            Ok((mut feed, selected)) if same_selection(&self.selected_channels, &selected) => {
                if feed.successful_channels == 0 && !selected.is_empty() {
                    logging::warn(
                        "Couldn't refresh any selected channels; keeping the previous feed.",
                    );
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

    /// metadata for the feed that is still current only.
    pub(super) fn handle_enriched(
        &mut self,
        owner: &Arc<AtomicBool>,
        selected: &[String],
        videos: Vec<VideoMetadata>,
    ) {
        if !self.owns_feed(owner) || !same_selection(&self.selected_channels, selected) {
            return;
        }
        merge_video_metadata(&mut self.videos, videos);
        self.persist_cache();
    }

    pub(super) fn load_feed(&mut self, ctx: &egui::Context) {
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
            self.set_status(
                Status::Notice,
                "Choose channels in Settings to build your feed.",
            );
            return;
        }
        self.cancel_feed();
        let cancel = CancelToken::new();
        let cancellation = cancel.shared();
        let (tx, rx) = mpsc::channel();
        self.event_rx = Some(rx);
        self.feed_cancel = Some(cancel);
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

    pub(super) fn save_selection(&mut self) {
        self.persist_cache();
    }

    pub(super) fn move_settings_channel(&mut self, channel_id: String, selected: bool) {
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

    pub(super) fn close_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        self.save_selection();
        self.pending_feed_refresh |= self.active_job == Some(ActiveJob::Login);
        self.load_feed(ctx);
    }

    pub(super) fn retain_images(&mut self) {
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

    pub(super) fn open_settings(&mut self, ctx: &egui::Context) {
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
        // publish RSS now; metadata enrichment below can take a while.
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
    // enrichment failures never reach the user; they only end the operation.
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

/// the Google Data API preset used by profile, subscriptions, and metadata.
pub(super) fn data_api_client() -> Result<Client, FeedError> {
    Ok(crate::platform::net::http_client(
        crate::platform::net::HttpPreset::DataApi,
    )?)
}
