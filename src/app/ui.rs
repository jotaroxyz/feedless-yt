mod card;
mod cookies;
mod feed;
mod header;
mod icons;
mod login;
mod player;
mod settings;
mod time_limit;
#[cfg(windows)]
mod updater;
mod widgets;

#[cfg(test)]
mod tests;

use super::{FeedlessApp, Page};
use eframe::egui;

#[cfg(all(test, windows))]
pub(in crate::app::ui) use super::CookieStatus;
#[cfg(test)]
pub(in crate::app::ui) use card::{
    video_card, watched_bar, VideoCardMetrics, CARD_GAP, VIDEO_CARD_METRICS,
};
#[cfg(test)]
pub(in crate::app::ui) use feed::{
    feed_toolbar_height, feed_toolbar_rows, grid_layout, FEED_CONTROL_HEIGHT, FEED_HEADING_GAP,
    FEED_PADDING,
};
#[cfg(test)]
pub(in crate::app::ui) use header::{profile_menu_button, ProfileMenuAction};
#[cfg(test)]
pub(in crate::app::ui) use icons::settings_close_button;
#[cfg(test)]
pub(in crate::app::ui) use player::{player_recommendations, TITLE_CARD_GAP};
#[cfg(test)]
pub(in crate::app::ui) use settings::{settings_channel_row, settings_window_frame, theme_swatch};
#[cfg(test)]
pub(in crate::app::ui) use widgets::{
    alert, animated_button, brand, card_text_job, content_rect, primary_button, secondary_button,
    with_scroll_hover,
};

impl FeedlessApp {
    pub(crate) fn central_panel(&mut self, ctx: &egui::Context) {
        let feed = self.page.keeps_feed_margin();
        let mut frame = egui::Frame::central_panel(&ctx.style());
        if feed {
            frame.inner_margin = egui::Margin::ZERO;
        }
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            if self.modal_visible() {
                ui.disable();
            } else {
                widgets::status_alerts(ui, self);
            }
            match self.page {
                Page::Login => self.login_view(ui),
                _ => self.feed_view(ui, ctx),
            }
        });
    }
}
