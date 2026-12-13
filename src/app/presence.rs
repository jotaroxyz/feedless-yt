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
            self.presence.main_since_ms = Some(chrono::Utc::now().timestamp_millis());
            self.presence.was_playing = self.playing().is_some();
        } else {
            self.presence.handle = None;
            self.presence.last = None;
            self.presence.id_missing_logged = false;
            self.presence.discovery_at = None;
        }
        self.save_preferences();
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
        if !playing_now && self.screen != Screen::Feed {
            if self.presence.last.is_some() {
                if let Some(handle) = &self.presence.handle {
                    handle.set(None);
                }
                self.presence.last = None;
            }
            return;
        }
        if self.presence.app_id.is_none() {
            // discovery runs once per enable (toggle-on); retrying file IO
            // on the UI thread every 30s is not worth it. the
            // presence discovery stamp records the attempt.
            if self.presence.discovery_at.is_some() {
                return;
            }
            self.presence.discovery_at = Some(Instant::now());
            match discover_discord_app_id() {
                Ok(Some(id)) => {
                    self.presence.app_id = Some(id);
                    self.presence.id_missing_logged = false;
                }
                Ok(None) => {
                    if !self.presence.id_missing_logged {
                        logging::debug("Discord presence: discord_app_id.json not found");
                        self.presence.id_missing_logged = true;
                    }
                    return;
                }
                Err(_) => {
                    if !self.presence.id_missing_logged {
                        logging::warn(
                            "Discord presence: could not read Discord app id configuration",
                        );
                        self.presence.id_missing_logged = true;
                    }
                    return;
                }
            }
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
                    self.presence.last_input_at,
                    Instant::now(),
                ),
                main_since_ms: self.presence.main_since_ms.unwrap_or(now_ms),
            });
        // paused activities omit timestamps, so an unchanged pause is
        // fully identical and the dedupe below suppresses resends;
        // play<->pause still differs (timestamps presence) and sends.
        if self.presence.last.as_ref() == Some(&activity) {
            return;
        }
        if let Some(handle) = &self.presence.handle {
            handle.set(Some(activity.clone()));
        }
        self.presence.last = Some(activity);
    }
}
