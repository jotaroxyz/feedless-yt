//! Discord Rich Presence snapshots and the AFK clock.

use super::{input_has_activity, FeedlessApp, Screen};
use crate::platform::{logging, storage::discover_discord_app_id};
use eframe::egui;
use std::time::{Duration, Instant};

impl FeedlessApp {
    pub(super) fn set_discord_presence(&mut self, enabled: bool) {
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

    pub(super) fn track_input(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input_has_activity(&input.events)) {
            self.last_input_at = Some(Instant::now());
        }
    }

    pub(super) fn sync_presence(&mut self, ctx: &egui::Context) {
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
            self.presence = Some(crate::platform::presence::Handle::new(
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
            .map(|video| crate::platform::presence::VideoSnap {
                title: video.title.clone(),
                channel: video.channel_title.clone(),
                anchor,
                opened_ms,
                duration_secs: video.duration,
            });
        let activity =
            crate::platform::presence::build_activity(&crate::platform::presence::Snapshot {
                dark: self.preferences.theme.palette().dark,
                now_ms,
                video: video.clone(),
                settings_visible: self.settings_visible(),
                sleeping: crate::platform::presence::is_sleeping(
                    self.last_input_at,
                    Instant::now(),
                ),
                main_since_ms: self.presence_main_since_ms.unwrap_or(now_ms),
            });
        // paused activities omit timestamps, so an unchanged pause is
        // fully identical and the dedupe below suppresses resends;
        // play<->pause still differs (timestamps presence) and sends.
        if self.presence_last.as_ref() == Some(&activity) {
            return;
        }
        if let Some(handle) = &self.presence {
            handle.set(Some(activity.clone()));
        }
        self.presence_last = Some(activity);
        self.presence_last_at = Some(Instant::now());
    }
}
