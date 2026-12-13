use super::super::FeedlessApp;
use super::card::{video_card, CARD_GAP, VIDEO_CARD_METRICS};
use super::widgets::{
    centered, content_rect, empty_state, section_font, show_all_history_button, with_scroll_hover,
};
use crate::data::model::{creator_photo_url, watched_fraction_for, Video};
use crate::design::tokens::{CARD_MIN_WIDTH, FONT_HEADING, SPACE_XL};
use eframe::egui::{self, Vec2};

pub(in crate::app::ui) const FEED_PADDING: f32 = SPACE_XL;
pub(in crate::app::ui) const FEED_HEADING_GAP: f32 = 9.0;

pub(in crate::app::ui) fn grid_layout(available: f32) -> (usize, f32) {
    let columns =
        (((available + CARD_GAP) / (CARD_MIN_WIDTH + CARD_GAP)).floor() as usize).clamp(1, 4);
    (
        columns,
        ((available - CARD_GAP * (columns - 1) as f32) / columns as f32).max(0.0),
    )
}

/// Shared frame of the feed and the watch-history page: a solid scrollbar
/// area inside the monitor-width cap, both borrowed spacing styles restored
/// afterwards.
#[derive(Clone, Copy)]
struct FeedFrame {
    scroll: egui::style::ScrollStyle,
    item_spacing: f32,
    columns: usize,
    width: f32,
    content_width: f32,
    left_padding: f32,
}

impl FeedFrame {
    fn begin(ui: &mut egui::Ui, ctx: &egui::Context) -> Self {
        let scroll = ui.spacing().scroll;
        let item_spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        ui.spacing_mut().item_spacing.y = CARD_GAP;
        let available = ui.available_rect_before_wrap();
        let content = content_rect(available, ctx);
        let content_width =
            (content.width() - ui.spacing().scroll.allocated_width() - 2.0 * FEED_PADDING).max(0.0);
        let left_padding = content.left() - available.left() + FEED_PADDING;
        let (columns, width) = grid_layout(content_width);
        Self {
            scroll,
            item_spacing,
            columns,
            width,
            content_width,
            left_padding,
        }
    }

    /// the padded card area inside the scroll area.
    fn content(&self, ui: &egui::Ui, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(
            ui.max_rect().min + Vec2::new(self.left_padding, FEED_PADDING),
            Vec2::new(self.content_width, (height - 2.0 * FEED_PADDING).max(0.0)),
        )
    }

    fn finish(&self, ui: &mut egui::Ui) {
        ui.spacing_mut().scroll = self.scroll;
        ui.spacing_mut().item_spacing.y = self.item_spacing;
    }
}

impl FeedlessApp {
    pub(in crate::app::ui) fn feed_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(video) = self.playing.clone() {
            self.player_page(ui, ctx, &video);
            return;
        }
        if self.watch_history_open {
            self.watch_history_page(ui, ctx);
            return;
        }
        let rect = ui.available_rect_before_wrap();
        ui.scope_builder(
            egui::UiBuilder::new().id_salt("feed").max_rect(rect),
            |ui| {
                self.feed_grid(ui, ctx);
            },
        );
    }

    /// watched videos, most recent first; fresh feed metadata preferred
    /// over the stored snapshot when the video is still in the feed.
    pub(in crate::app::ui) fn history_videos(&self) -> Vec<Video> {
        self.watch_history
            .iter()
            .map(|watched| {
                self.videos
                    .iter()
                    .find(|video| video.video_id == watched.video_id)
                    .unwrap_or(watched)
                    .clone()
            })
            .collect()
    }

    pub(in crate::app::ui) fn feed_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut clicked = None;
        let mut show_full_history = false;
        let frame = FeedFrame::begin(ui, ctx);
        let FeedFrame {
            columns,
            width,
            content_width: available_width,
            ..
        } = frame;
        let history_videos = self.history_videos();
        let feed_indices: Vec<usize> = self
            .videos
            .iter()
            .enumerate()
            .filter(|(_, video)| {
                !self
                    .watch_history
                    .iter()
                    .any(|watched| watched.video_id == video.video_id)
            })
            .map(|(index, _)| index)
            .collect();
        let rows = if self.selected_channels.is_empty() {
            0
        } else {
            feed_indices.len().div_ceil(columns)
        };
        let card_height = VIDEO_CARD_METRICS.height(ctx, width);
        let has_history = !history_videos.is_empty();
        // the shelf row holds cards only (no scrollbar); overflow gets a
        // Show-all button in the last visible slot instead.
        let history_row_height = card_height;
        let history_heading = ui.painter().layout_no_wrap(
            "Watch history".into(),
            section_font(FONT_HEADING),
            ui.visuals().strong_text_color(),
        );
        let feed_heading = ui.painter().layout_no_wrap(
            "For you".into(),
            section_font(FONT_HEADING),
            ui.visuals().strong_text_color(),
        );
        let headings_height: f32 = [
            has_history.then_some(history_heading.size().y),
            Some(feed_heading.size().y),
        ]
        .into_iter()
        .flatten()
        .sum();
        let history_block = if has_history {
            history_row_height + CARD_GAP
        } else {
            0.0
        };
        let prefix = FEED_PADDING
            + headings_height
            + history_block
            + CARD_GAP
            + if has_history { FEED_HEADING_GAP } else { 0.0 };
        let pitch = card_height + CARD_GAP;
        let height = prefix + (rows as f32 * pitch - CARD_GAP).max(0.0) + FEED_PADDING;
        // clamp before laying out the visible rows.
        let scroll_id = ui.make_persistent_id(egui::Id::new("scroll_area"));
        let card_size = Vec2::new(width, card_height);
        let resized = ui.data_mut(|data| {
            let previous =
                data.get_temp_mut_or_insert_with(scroll_id.with("card_size"), || card_size);
            std::mem::replace(previous, card_size) != card_size
        });
        if resized {
            // grid cells use the previous pass's sizes; settle them before painting a resize.
            ctx.request_discard("feed card size changed");
        }
        if rows > 0 {
            if let Some(mut state) = egui::scroll_area::State::load(ctx, scroll_id) {
                state.offset.y = state
                    .offset
                    .y
                    .clamp(0.0, (height - ui.available_height()).max(0.0));
                state.store(ctx, scroll_id);
            }
        }
        let mut layout_offset = 0.0;
        let scroll = with_scroll_hover(ui, egui::Id::new("scroll_area"), |ui, style| {
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    layout_offset = viewport.min.y;
                    ui.set_style(style.clone());
                    ui.set_min_height(height);
                    let content = frame.content(ui, height);
                    let body = ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("feed_content")
                            .max_rect(content),
                        |ui| {
                            if has_history {
                                ui.label(history_heading.clone());
                                let history_bottom = FEED_PADDING
                                    + history_heading.size().y
                                    + history_row_height
                                    + CARD_GAP;
                                if viewport.max.y > FEED_PADDING && viewport.min.y < history_bottom
                                {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = CARD_GAP;
                                        let overflow = history_videos.len() > columns;
                                        let visible = if overflow {
                                            columns.saturating_sub(1)
                                        } else {
                                            history_videos.len()
                                        };
                                        for video in &history_videos[..visible] {
                                            let creator_photo =
                                                creator_photo_url(video, &self.subscriptions);
                                            if video_card(
                                                ui,
                                                video,
                                                creator_photo,
                                                &mut self.images,
                                                width,
                                                watched_fraction_for(&self.watch_progress, video),
                                            ) {
                                                clicked = Some(video.clone());
                                            }
                                        }
                                        if overflow
                                            && show_all_history_button(
                                                ui,
                                                width,
                                                VIDEO_CARD_METRICS.image_height(width),
                                                history_videos.len() - visible,
                                            )
                                        {
                                            show_full_history = true;
                                        }
                                    });
                                } else {
                                    ui.allocate_space(Vec2::new(
                                        available_width,
                                        history_row_height,
                                    ));
                                }
                                ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                            }
                            ui.label(feed_heading.clone());
                            ui.spacing_mut().item_spacing.y = CARD_GAP;
                            if self.selected_channels.is_empty() {
                                empty_state(
                                    ui,
                                    "Choose channels to shape your feed.",
                                    "Open Settings from your profile to get started.",
                                );
                                return;
                            }
                            if self.busy() && self.videos.is_empty() {
                                centered(ui, |ui| {
                                    ui.add_space(120.0);
                                    ui.spinner();
                                    ui.label("Loading your selected channels…");
                                });
                                return;
                            }
                            if feed_indices.is_empty() {
                                if !has_history {
                                    empty_state(
                                        ui,
                                        "No videos found yet.",
                                        "Press F5 or select another channel.",
                                    );
                                }
                                return;
                            }
                            let clip_margin = ui.visuals().clip_rect_margin;
                            let mut first = ((viewport.min.y - clip_margin - prefix).max(0.0)
                                / pitch)
                                .floor() as usize;
                            let mut last = ((viewport.max.y + clip_margin - prefix).max(0.0)
                                / pitch)
                                .ceil() as usize
                                + 1;
                            if last > rows {
                                first = rows.saturating_sub(last - first);
                                last = rows;
                            }
                            let range = first..last;
                            ui.add_space(first as f32 * pitch);
                            #[cfg(test)]
                            super::tests::record_rows(ui, range.clone(), columns, width, prefix);
                            egui::Grid::new("video_grid")
                                .num_columns(columns)
                                .start_row(range.start)
                                .spacing(Vec2::splat(CARD_GAP))
                                .show(ui, |ui| {
                                    let end = (range.end * columns).min(feed_indices.len());
                                    for (index, &video_index) in
                                        feed_indices[range.start * columns..end].iter().enumerate()
                                    {
                                        let video = &self.videos[video_index];
                                        let creator_photo =
                                            creator_photo_url(video, &self.subscriptions);
                                        if video_card(
                                            ui,
                                            video,
                                            creator_photo,
                                            &mut self.images,
                                            width,
                                            watched_fraction_for(&self.watch_progress, video),
                                        ) {
                                            clicked = Some(video.clone());
                                        }
                                        if (index + 1) % columns == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        },
                    );
                    ui.expand_to_include_rect(body.response.rect.expand(FEED_PADDING));
                })
        });
        if rows == 0
            && (layout_offset < 0.0
                || layout_offset > (scroll.content_size.y - scroll.inner_rect.height()).max(0.0))
        {
            // egui clamps after painting; use its corrected offset before display.
            ctx.request_discard("empty feed scroll offset out of bounds");
        }
        frame.finish(ui);
        #[cfg(test)]
        super::tests::record_scroll(ctx, &scroll);
        if let Some(video) = clicked {
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
        if show_full_history {
            self.watch_history_open = true;
            ctx.request_repaint();
        }
    }

    pub(in crate::app::ui) fn watch_history_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        let mut clicked = None;
        let frame = FeedFrame::begin(ui, ctx);
        let FeedFrame { columns, width, .. } = frame;
        let history = self.history_videos();
        let rows = history.len().div_ceil(columns);
        let card_height = VIDEO_CARD_METRICS.height(ctx, width);
        let heading = ui.painter().layout_no_wrap(
            "Watch history".into(),
            section_font(FONT_HEADING),
            ui.visuals().strong_text_color(),
        );
        let pitch = card_height + CARD_GAP;
        let prefix = FEED_PADDING + heading.size().y + FEED_HEADING_GAP;
        let height = if rows == 0 {
            prefix + FEED_PADDING
        } else {
            prefix + rows as f32 * pitch - CARD_GAP + FEED_PADDING
        };
        let scroll = with_scroll_hover(
            ui,
            egui::Id::new("watch_history_page_scroll"),
            |ui, style| {
                egui::ScrollArea::vertical()
                    .id_salt("watch_history_page")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_style(style.clone());
                        ui.set_min_height(height);
                        let content = frame.content(ui, height);
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("watch_history_content")
                                .max_rect(content),
                            |ui| {
                                ui.label(heading.clone());
                                ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                                if history.is_empty() {
                                    ui.add_space(CARD_GAP);
                                    empty_state(ui, "No videos watched yet.", "");
                                    return;
                                }
                                #[cfg(test)]
                                super::tests::record_rows(ui, 0..rows, columns, width, prefix);
                                egui::Grid::new("watch_history_grid")
                                    .num_columns(columns)
                                    .spacing(Vec2::splat(CARD_GAP))
                                    .show(ui, |ui| {
                                        for (index, video) in history.iter().enumerate() {
                                            let creator_photo =
                                                creator_photo_url(video, &self.subscriptions);
                                            if video_card(
                                                ui,
                                                video,
                                                creator_photo,
                                                &mut self.images,
                                                width,
                                                watched_fraction_for(&self.watch_progress, video),
                                            ) {
                                                clicked = Some(video.clone());
                                            }
                                            if (index + 1) % columns == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            },
                        );
                    })
            },
        );
        frame.finish(ui);
        #[cfg(test)]
        super::tests::record_scroll(ctx, &scroll);
        #[cfg(not(test))]
        let _ = &scroll;
        if let Some(video) = clicked {
            self.watch_history_open = false;
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
    }
}
