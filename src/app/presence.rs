use super::format::presence_thumbnail_url;
use super::{input_has_activity, spawn_worker, CancelToken, FeedlessApp, Job, Page, PresenceAppId};
use crate::platform::{logging, storage::discover_discord_app_id};
use eframe::egui;
use std::borrow::Cow;
use std::sync::mpsc;
use std::time::{Duration, Instant};

impl FeedlessApp {
    pub(super) fn set_discord_presence(&mut self, enabled: bool) {
        self.preferences.discord_presence = enabled;
        if enabled {
            self.presence.main_since_ms = Some(chrono::Utc::now().timestamp_millis());
            self.presence.was_playing = self.playing().is_some();
        } else {
            self.clear_presence();
        }
        self.save_preferences();
    }

    pub(super) fn clear_presence(&mut self) {
        self.presence.handle = None;
        self.presence.last = None;
        self.presence.app_id_job = None;
        self.presence.id_missing_logged = false;
        self.presence.discovery_at = None;
    }

    pub(super) fn track_input(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input_has_activity(&input.events)) {
            self.presence.last_input_at = Some(Instant::now());
        }
    }

    pub(super) fn sync_presence(&mut self, ctx: &egui::Context) {
        if !self.preferences.discord_presence {
            self.presence.handle = None;
            self.presence.last = None;
            self.presence.app_id_job = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
        let now_ms = chrono::Utc::now().timestamp_millis();
        let playing_now = self.playing().is_some();
        if self.presence.was_playing && !playing_now {
            self.presence.main_since_ms = Some(now_ms);
        }
        self.presence.was_playing = playing_now;
        if self.presence.main_since_ms.is_none() {
            self.presence.main_since_ms = Some(now_ms);
        }
        if !playing_now && self.page == Page::Login {
            if self.presence.last.is_some() {
                if let Some(handle) = &self.presence.handle {
                    handle.set(None);
                }
                self.presence.last = None;
            }
            return;
        }
        if self.presence.app_id.is_none() {
            self.poll_presence_app_id();
        }
        if self.presence.app_id.is_none() {
            if self.presence.discovery_at.is_none() {
                self.start_presence_app_id(ctx);
            }
            return;
        }
        if self.presence.handle.is_none() {
            self.presence.handle = Some(crate::platform::presence::Handle::new(
                self.presence.app_id.clone().unwrap_or_default(),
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
            .playing()
            .map(|video| crate::platform::presence::VideoSnap {
                title: video.title.clone(),
                channel: video.channel_title.clone(),
                thumbnail_url: presence_thumbnail_url(video).map(Cow::into_owned),
                anchor,
                opened_ms,
                duration_secs: video.duration,
            });
        let activity =
            crate::platform::presence::build_activity(&crate::platform::presence::Snapshot {
                dark: self.preferences.theme.palette().dark,
                now_ms,
                video,
                settings_visible: self.settings_visible(),
                sleeping: crate::platform::presence::is_sleeping(
                    self.presence.last_input_at,
                    Instant::now(),
                ),
                main_since_ms: self.presence.main_since_ms.unwrap_or(now_ms),
            });
        if self.presence.last.as_ref() == Some(&activity) {
            return;
        }
        if let Some(handle) = &self.presence.handle {
            handle.set(Some(activity.clone()));
        }
        self.presence.last = Some(activity);
    }

    fn start_presence_app_id(&mut self, ctx: &egui::Context) {
        self.presence.discovery_at = Some(Instant::now());
        let cancel = CancelToken::new();
        let (tx, result) = mpsc::channel();
        spawn_worker(ctx, move || {
            let result = match discover_discord_app_id() {
                Ok(Some(id)) => PresenceAppId::Found(id),
                Ok(None) => PresenceAppId::Missing,
                Err(_) => PresenceAppId::Error,
            };
            let _ = tx.send(result);
        });
        self.presence.app_id_job = Some(Job::new(cancel, result));
    }

    fn poll_presence_app_id(&mut self) {
        let Some(reply) = self
            .presence
            .app_id_job
            .as_mut()
            .and_then(|job| job.take_reply(|| PresenceAppId::Error))
        else {
            return;
        };
        self.presence.app_id_job = None;
        match reply {
            PresenceAppId::Found(id) => {
                self.presence.app_id = Some(id);
                self.presence.id_missing_logged = false;
            }
            PresenceAppId::Missing => {
                if !self.presence.id_missing_logged {
                    logging::debug("Discord presence: discord_app_id.json not found");
                    self.presence.id_missing_logged = true;
                }
            }
            PresenceAppId::Error => {
                if !self.presence.id_missing_logged {
                    logging::warn("Discord presence: could not read Discord app id configuration");
                    self.presence.id_missing_logged = true;
                }
            }
        }
    }
}
