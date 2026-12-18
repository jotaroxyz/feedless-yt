#[cfg(windows)]
use super::{feed_shortcuts_enabled, PlaybackState, HEADER_HEIGHT};
use super::{monitor_pixels, spawn_worker, text, CancelToken, FeedlessApp, Job, Page, Status};
#[cfg(windows)]
use crate::data::model::record_watch_progress;
#[cfg(windows)]
use crate::playback::player;
use crate::{
    data::model::{resume_position_seconds, validate_video_id, Video},
    platform::logging,
    playback::stream,
};
use eframe::egui;
use std::sync::mpsc;
#[cfg(windows)]
use std::time::Duration;
use std::time::Instant;

pub(super) enum StreamFailure {
    #[cfg(windows)]
    SessionRequired(String),
    Failed(String),
}

impl FeedlessApp {
    pub(super) fn playing(&self) -> Option<&Video> {
        self.playback
            .as_ref()
            .and_then(|state| state.video.as_ref())
    }

    pub(super) fn playback_work(&self) -> bool {
        #[cfg(windows)]
        {
            self.playback
                .as_ref()
                .is_some_and(|state| state.job.is_some() || state.player.is_some())
        }
        #[cfg(not(windows))]
        {
            self.playback
                .as_ref()
                .is_some_and(|state| state.job.is_some())
        }
    }

    pub(super) fn set_fullscreen(&mut self, fullscreen: bool) {
        let Some(state) = &mut self.playback else {
            return;
        };
        state.fullscreen = fullscreen;
        #[cfg(windows)]
        if let Some(player) = &state.player {
            let _ = player.set_fullscreen(fullscreen);
        }
    }

    pub(super) fn start_stream(&mut self, video: &Video, ctx: &egui::Context) {
        if validate_video_id(&video.video_id).is_err() {
            self.set_status(Status::Error, text::INVALID_VIDEO_ID);
            return;
        }
        #[cfg(windows)]
        {
            self.flush_playback_reports();
        }
        let Some(state) = &mut self.playback else {
            return;
        };
        #[cfg(windows)]
        {
            state.player = None;
        }
        state.stop();
        state.subscriber_count = None;
        state.fullscreen = false;
        state.last_progress_save = None;
        let now_ms = chrono::Utc::now().timestamp_millis();
        state.started_ms = now_ms;
        let start_seconds = resume_position_seconds(&self.workspace.watch_progress, video);
        state.progress_anchor = Some(crate::platform::presence::Anchor {
            report_ms: now_ms,
            position_secs: start_seconds,
            duration_secs: video.duration.unwrap_or(0),
            paused: true,
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        logging::info(format!("opening video {}", video.video_id));
        state.video = Some(video.clone());
        self.error = None;
        self.notice = None;
        let id = video.video_id.clone();
        let cookies = self.preferences.cookies.clone();
        let volume = self.preferences.volume_percent();
        let monitor = monitor_pixels(ctx);
        #[cfg(windows)]
        let session_path = self.session_path.clone();
        let palette = self.preferences.theme.palette();
        let background = (
            palette.background.r(),
            palette.background.g(),
            palette.background.b(),
        );
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        state.job = Some(Job::new(cancel, result));
        spawn_worker(ctx, move || {
            let result = stream::resolve(
                &id,
                &cookies,
                start_seconds,
                background,
                stream::PlaybackOptions {
                    #[cfg(windows)]
                    session_path,
                    media: stream::MediaOptions {
                        volume_percent: volume,
                        monitor,
                    },
                },
                flag,
            )
            .map_err(|error| {
                logging::debug(format!("playback resolve failed: {error:?}"));
                let message = text::playback(&error);
                #[cfg(windows)]
                if error.session_required() {
                    return StreamFailure::SessionRequired(message);
                }
                StreamFailure::Failed(message)
            });
            let _ = tx.send(result);
        });
    }

    #[cfg(windows)]
    pub(super) fn flush_playback_progress(&mut self) {
        let Some((position, duration, playing)) = newest_progress(&self.take_player_events())
        else {
            return;
        };
        self.apply_playback_report(position, duration, playing);
    }

    #[cfg(windows)]
    pub(super) fn flush_playback_reports(&mut self) {
        let events = self.take_player_events();
        if let Some((position, duration, playing)) = newest_progress(&events) {
            self.apply_playback_report(position, duration, playing);
        }
        self.apply_volume(newest_volume(&events));
    }

    #[cfg(windows)]
    pub(super) fn take_player_events(&self) -> Vec<player::PlayerEvent> {
        self.playback
            .as_ref()
            .and_then(|state| state.player.as_ref())
            .map(|player| player.drain_events())
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub(super) fn apply_playback_report(&mut self, position: u64, duration: u64, playing: bool) {
        self.anchor_playback_progress(position, duration, playing);
        let Some(video) = self.playing().cloned() else {
            return;
        };
        if record_watch_progress(
            &mut self.workspace.watch_history,
            &mut self.workspace.watch_progress,
            video,
            position,
            duration,
        ) {
            if let Some(state) = &mut self.playback {
                state.last_progress_save = Some(Instant::now());
            }
            self.persist_cache();
        }
    }

    #[cfg(windows)]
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

    #[cfg(windows)]
    pub(super) fn progress_save_due(&self) -> bool {
        self.playback
            .as_ref()
            .and_then(|state| state.last_progress_save)
            .is_none_or(|saved| saved.elapsed() >= Duration::from_secs(30))
    }

    #[cfg(windows)]
    pub(super) fn note_playback_progress(&mut self, position: u64, duration: u64, playing: bool) {
        self.presence.last_input_at = Some(Instant::now());
        if self.progress_save_due() {
            self.apply_playback_report(position, duration, playing);
        } else {
            self.anchor_playback_progress(position, duration, playing);
        }
    }

    #[cfg(windows)]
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
        let resolved = self.playback.as_mut().and_then(|state| {
            state.job.as_mut().and_then(|job| {
                job.take_reply(|| {
                    Err(StreamFailure::Failed(
                        "Playback helper stopped. Retry playback.".into(),
                    ))
                })
            })
        });
        if let Some(result) = resolved {
            match result {
                Ok(media) => {
                    if media.remembered_session {
                        logging::info("Using the remembered browser session.");
                    }
                    if let Some(state) = &mut self.playback {
                        state.subscriber_count = media.subscriber_count;
                        state.media = Some(media);
                    }
                }
                Err(StreamFailure::Failed(error)) => self.set_status(Status::Error, error),
                #[cfg(windows)]
                Err(StreamFailure::SessionRequired(error)) => {
                    self.set_status(Status::Error, error);
                    self.request_playback_session(ctx);
                }
            }
        }
        #[cfg(windows)]
        {
            let events = self.take_player_events();
            let fullscreen = newest_fullscreen(&events);
            let progress = newest_progress(&events);
            let volume = newest_volume(&events);
            for event in events {
                match event {
                    player::PlayerEvent::Refresh => {
                        if feed_shortcuts_enabled(self.page, self.popup_visible()) {
                            self.load_feed(ctx);
                        }
                    }
                    player::PlayerEvent::Fullscreen(value) => {
                        if self.popup_visible() {
                            let playback = self.playback.as_ref();
                            let current = playback.is_some_and(|state| state.fullscreen);
                            self.set_fullscreen(current);
                        } else if fullscreen == Some(value) {
                            self.set_fullscreen(value);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(value));
                        }
                    }
                    player::PlayerEvent::PlaybackError => {
                        logging::debug("playback page reported an error");
                        self.flush_playback_progress();
                        if let Some(state) = &mut self.playback {
                            state.player = None;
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
        #[cfg(windows)]
        {
            self.flush_playback_progress();
        }
        self.playback = None;
        self.page = Page::Feed;
        self.presence.last_input_at = Some(Instant::now());
    }

    pub(super) fn open_video(&mut self, video: &Video, ctx: &egui::Context) {
        if validate_video_id(&video.video_id).is_err() {
            self.set_status(Status::Error, text::INVALID_VIDEO_ID);
            return;
        }
        #[cfg(windows)]
        {
            if self.playback.is_none() {
                self.playback = Some(PlaybackState::default());
            }
            self.page = Page::Player;
            self.start_stream(video, ctx);
        }
        #[cfg(not(windows))]
        {
            if let Err(error) = webbrowser::open(&format!(
                "https://www.youtube.com/watch?v={}",
                video.video_id
            )) {
                self.set_status(Status::Error, format!("Could not open video: {error}"));
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn sync_player(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let modal_paused = self.modal_visible();
        let excluded = self.popup_occlusion_rect(ctx);
        let Some(state) = &mut self.playback else {
            return;
        };
        let Some(media) = state.media.as_ref() else {
            state.player = None;
            return;
        };
        let Some(bounds) = state.bounds else {
            return;
        };
        let screen = ctx.screen_rect();
        let clip = if state.fullscreen {
            screen
        } else {
            egui::Rect::from_min_max(
                egui::pos2(screen.min.x, screen.min.y + HEADER_HEIGHT),
                screen.max,
            )
        };
        let result = if let Some(player) = &mut state.player {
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
                state.player = Some(player);
            })
        };
        if let Err(error) = result {
            state.player = None;
            state.stop();
            self.set_status(
                Status::Error,
                format!("Could not open the in-app player: {error}"),
            );
        }
    }
}

#[cfg(windows)]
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

#[cfg(windows)]
pub(super) fn newest_volume(events: &[player::PlayerEvent]) -> Option<u8> {
    events.iter().rev().find_map(|event| match *event {
        player::PlayerEvent::Volume(volume) => Some(volume),
        _ => None,
    })
}

#[cfg(windows)]
pub(super) fn newest_fullscreen(events: &[player::PlayerEvent]) -> Option<bool> {
    events.iter().rev().find_map(|event| match *event {
        player::PlayerEvent::Fullscreen(value) => Some(value),
        _ => None,
    })
}
