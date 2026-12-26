use super::FeedlessApp;
use eframe::egui;
use std::time::{Duration, Instant};

pub(super) const DEFAULT_TIME_LIMIT_MINUTES: u32 = 30;
pub(super) const MIN_TIME_LIMIT_MINUTES: u32 = 1;
pub(super) const MAX_TIME_LIMIT_MINUTES: u32 = 1440;

#[derive(Default)]
pub(super) struct TimeLimitState {
    pub(super) started_at: Option<Instant>,
    pub(super) reminded: bool,
    pub(super) reminder_open: bool,
}

impl FeedlessApp {
    pub(super) fn set_time_limit(&mut self, limit: Option<u32>) {
        let limit =
            limit.map(|minutes| minutes.clamp(MIN_TIME_LIMIT_MINUTES, MAX_TIME_LIMIT_MINUTES));
        self.preferences.time_limit_minutes = limit;
        self.time_limit.reminded = false;
        if limit.is_none() {
            self.time_limit.reminder_open = false;
        }
        self.save_preferences();
    }

    pub(super) fn dismiss_time_limit(&mut self) {
        self.time_limit.reminder_open = false;
        self.time_limit.reminded = true;
    }

    pub(super) fn reset_time_limit(&mut self) {
        self.time_limit.reminded = false;
        self.time_limit.reminder_open = false;
    }

    pub(super) fn poll_time_limit(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let started = *self.time_limit.started_at.get_or_insert(now);
        let Some(minutes) = self.preferences.time_limit_minutes else {
            return;
        };
        let minutes = minutes.clamp(MIN_TIME_LIMIT_MINUTES, MAX_TIME_LIMIT_MINUTES);
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= limit {
            if !self.time_limit.reminded {
                self.time_limit.reminded = true;
                self.time_limit.reminder_open = true;
                ctx.memory_mut(|memory| memory.close_popup());
            }
        } else {
            ctx.request_repaint_after(limit - elapsed);
        }
    }
}
