//! native playback: stream resolution, player reports, and progress persistence.

use super::{monitor_pixels, spawn_worker, CancelToken, FeedlessApp, Status};
#[cfg(target_os = "windows")]
use super::{PlaybackState, HEADER_HEIGHT};
#[cfg(target_os = "windows")]
use crate::data::model::record_watch_progress;
#[cfg(target_os = "windows")]
use crate::playback::player;
use crate::{
    data::model::{resume_position_seconds, validate_video_id, Video},
    platform::logging,
    playback::stream,
};
use eframe::egui;
use std::sync::mpsc;
#[cfg(target_os = "windows")]
use std::time::Duration;
use std::time::Instant;

impl FeedlessApp {
    pub(super) fn start_stream(&mut self, video: &Video, ctx: &egui::Context) {
        if let Err(error) = validate_video_id(&video.video_id) {
            self.set_status(Status::Error, error.to_string());
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.flush_playback_reports();
        }
        let Some(state) = &mut self.playback else {
            return;
        };
        #[cfg(target_os = "windows")]
        {
            self.player = None;
        }
        state.stop();
        state.cancel = CancelToken::new();
        state.subscriber_count = None;
        state.fullscreen = false;
        state.last_progress_save = None;
        let now_ms = chrono::Utc::now().timestamp_millis();
        state.started_ms = now_ms;
        // seed paused: extraction/buffering must not run the presence
        // clock; the first playing player report anchors elapsed.
        state.progress_anchor = Some(crate::platform::presence::Anchor {
            report_ms: now_ms,
            position_secs: resume_position_seconds(&self.watch_progress, video),
            duration_secs: video.duration.unwrap_or(0),
            paused: true,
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
        let cancel = state.cancel.shared();
        let (tx, rx) = mpsc::channel();
        state.result = Some(rx);
        spawn_worker(ctx, move || {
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
        });
    }

    /// close, playback error, and app exit always save the last queued report.
    /// the player is torn down (or the app is exiting) right after, so its
    /// other queued events no longer matter.
    #[cfg(target_os = "windows")]
    pub(super) fn flush_playback_progress(&mut self) {
        let Some((position, duration, playing)) = newest_progress(&self.take_player_events())
        else {
            return;
        };
        self.apply_playback_report(position, duration, playing);
    }

    /// video switch: the player instance is replaced right after, so its
    /// newest progress and volume reports are flushed from one drain.
    #[cfg(target_os = "windows")]
    pub(super) fn flush_playback_reports(&mut self) {
        let events = self.take_player_events();
        if let Some((position, duration, playing)) = newest_progress(&events) {
            self.apply_playback_report(position, duration, playing);
        }
        self.apply_volume(newest_volume(&events));
    }

    /// drains the player event queue once; no player means no reports.
    #[cfg(target_os = "windows")]
    pub(super) fn take_player_events(&self) -> Vec<player::PlayerEvent> {
        self.player
            .as_ref()
            .map(|player| player.drain_events())
            .unwrap_or_default()
    }

    /// One player report: refresh the presence anchor, then record and
    /// persist watch progress. Flush points always save; the poll path
    /// anchors every report but saves only when its autosave is due.
    #[cfg(target_os = "windows")]
    pub(super) fn apply_playback_report(&mut self, position: u64, duration: u64, playing: bool) {
        self.anchor_playback_progress(position, duration, playing);
        let Some(video) = self.playing.clone() else {
            return;
        };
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
    pub(super) fn anchor_playback_progress(&mut self, position: u64, duration: u64, playing: bool) {
        if let Some(state) = &mut self.playback {
            state.progress_anchor = Some(crate::platform::presence::Anchor {
                report_ms: chrono::Utc::now().timestamp_millis(),
                position_secs: position,
                duration_secs: duration,
                paused: !playing,
            });
        }
    }

    /// the poll path's autosave rule: at most one save per 30 s.
    #[cfg(target_os = "windows")]
    pub(super) fn progress_save_due(&self) -> bool {
        self.playback
            .as_ref()
            .and_then(|state| state.last_progress_save)
            .is_none_or(|saved| saved.elapsed() >= Duration::from_secs(30))
    }

    /// one poll-path progress report: AFK clock, presence anchor, and a
    /// gated autosave.
    #[cfg(target_os = "windows")]
    pub(super) fn note_playback_progress(&mut self, position: u64, duration: u64, playing: bool) {
        // WebView2 input is invisible to egui; player progress reports are
        // the only sign of watching activity, so they refresh the AFK clock
        // on every report.
        self.last_input_at = Some(Instant::now());
        if self.progress_save_due() {
            self.apply_playback_report(position, duration, playing);
        } else {
            self.anchor_playback_progress(position, duration, playing);
        }
    }

    /// persists a player-reported volume; `None` is no report.
    #[cfg(target_os = "windows")]
    pub(super) fn apply_volume(&mut self, volume: Option<u8>) {
        let Some(volume) = volume else {
            return;
        };
        if self.preferences.volume != Some(volume) {
            self.preferences.volume = Some(volume);
            self.save_preferences();
        }
    }

    pub(super) fn poll_playback(&mut self, ctx: &egui::Context) {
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
                    Err(error) => self.set_status(Status::Error, error),
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            let events = self.take_player_events();
            // a pass can carry repeated reports (progress fires per
            // timeupdate); the per-kind slots this replaced kept the newest
            // value only, so superseded reports do not act.
            let fullscreen = newest_fullscreen(&events);
            let progress = newest_progress(&events);
            let volume = newest_volume(&events);
            for event in events {
                match event {
                    // idempotent: `load_feed` guards its own work.
                    player::PlayerEvent::Refresh => self.load_feed(ctx),
                    player::PlayerEvent::Fullscreen(value) => {
                        if fullscreen == Some(value) {
                            if let Some(state) = &mut self.playback {
                                state.fullscreen = value;
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(value));
                        }
                    }
                    // teardown ends the pass: later reports belong to a
                    // player that no longer exists.
                    player::PlayerEvent::PlaybackError => {
                        self.flush_playback_progress();
                        self.player = None;
                        if let Some(state) = &mut self.playback {
                            state.stop();
                            state.fullscreen = false;
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                        self.set_status(Status::Error, player::PLAYBACK_ERROR);
                        break;
                    }
                    player::PlayerEvent::Progress {
                        position,
                        duration,
                        playing,
                    } => {
                        if progress == Some((position, duration, playing)) {
                            self.note_playback_progress(position, duration, playing);
                        }
                    }
                    player::PlayerEvent::Volume(reported) => {
                        if volume == Some(reported) {
                            self.apply_volume(Some(reported));
                        }
                    }
                }
            }
        }
    }

    pub(super) fn close_player(&mut self) {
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

    pub(super) fn open_video(&mut self, video: &Video, ctx: &egui::Context) {
        if let Err(error) = validate_video_id(&video.video_id) {
            self.set_status(Status::Error, error.to_string());
            return;
        }
        #[cfg(target_os = "windows")]
        {
            if self.playback.is_none() {
                self.playback = Some(PlaybackState {
                    cancel: CancelToken::new(),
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
                self.set_status(Status::Error, format!("Could not open video: {error}"));
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub(super) fn sync_player(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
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
            self.set_status(
                Status::Error,
                format!("Could not open the in-app player: {error}"),
            );
        }
    }
}

/// newest progress report of one drained pass; the app acted on at most one
/// per pass before the queue existed.
#[cfg(target_os = "windows")]
pub(super) fn newest_progress(events: &[player::PlayerEvent]) -> Option<(u64, u64, bool)> {
    events.iter().rev().find_map(|event| match *event {
        player::PlayerEvent::Progress {
            position,
            duration,
            playing,
        } => Some((position, duration, playing)),
        _ => None,
    })
}

/// newest volume report of one drained pass.
#[cfg(target_os = "windows")]
pub(super) fn newest_volume(events: &[player::PlayerEvent]) -> Option<u8> {
    events.iter().rev().find_map(|event| match *event {
        player::PlayerEvent::Volume(volume) => Some(volume),
        _ => None,
    })
}

/// newest fullscreen request of one drained pass.
#[cfg(target_os = "windows")]
pub(super) fn newest_fullscreen(events: &[player::PlayerEvent]) -> Option<bool> {
    events.iter().rev().find_map(|event| match *event {
        player::PlayerEvent::Fullscreen(value) => Some(value),
        _ => None,
    })
}
