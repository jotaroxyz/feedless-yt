//! feed selection, launch, and cancellation.

use super::format::video_thumbnail_url;
use super::{spawn_worker, ActiveJob, Event, FeedOwnerHandle, FeedlessApp, Status};
use crate::{
    data::model::{Video, VideoMetadata},
    feed::{
        auth::{session_access, OAuthClient, Session},
        rss,
        youtube::fetch_video_metadata,
    },
    platform::logging,
};
use anyhow::{anyhow, Result};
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
    pub(super) fn owns_feed(&self, owner: &Arc<AtomicBool>) -> bool {
        self.feed_owner
            .as_ref()
            .is_some_and(|current| current.cancellation.shares(owner))
            && !owner.load(Ordering::Relaxed)
    }

    pub(super) fn cancel_feed(&mut self) {
        self.feed_owner = None;
        if self.active_job == Some(ActiveJob::Feed) {
            self.active_job = None;
        }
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

/// the Google Data API preset used by profile, subscriptions, and metadata.
pub(super) fn data_api_client() -> Result<Client> {
    Ok(crate::platform::net::http_client(
        crate::platform::net::HttpPreset::DataApi,
    )?)
}
