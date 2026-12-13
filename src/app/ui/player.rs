use super::super::format::abbreviated_count;
use super::super::FeedlessApp;
use super::card::{video_card, CARD_GAP};
use super::widgets::{avatar, card_text_job, content_rect, secondary_button, section_title};
use crate::data::model::{creator_photo_url, watched_fraction_for, Video};
use crate::design::tokens::{AVATAR, FONT_HEADING, FONT_SMALL, RADIUS_MD};
use eframe::egui::{self, RichText, Vec2};

pub(in crate::app::ui) const WANT_MORE_LIMIT: usize = 2;
pub(in crate::app::ui) const FOR_YOU_LIMIT: usize = 10;
pub(in crate::app::ui) const TITLE_CARD_GAP: f32 = 9.0;

/// Player recommendations, latest first (published descending, video ID
/// ascending on ties, matching `model::sort_videos`): up to two from the
/// current channel, then up to ten from other channels. The playing video
/// is excluded from both.
pub(in crate::app::ui) fn player_recommendations<'a>(
    videos: &'a [Video],
    current: &Video,
) -> (Vec<&'a Video>, Vec<&'a Video>) {
    let same_channel =
        |other: &Video| !current.channel_id.is_empty() && other.channel_id == current.channel_id;
    let mut sorted: Vec<&Video> = videos
        .iter()
        .filter(|other| other.video_id != current.video_id)
        .collect();
    sorted.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| a.video_id.cmp(&b.video_id))
    });
    let same = sorted
        .iter()
        .filter(|other| same_channel(other))
        .take(WANT_MORE_LIMIT)
        .copied()
        .collect();
    let others = sorted
        .iter()
        .filter(|other| !same_channel(other))
        .take(FOR_YOU_LIMIT)
        .copied()
        .collect();
    (same, others)
}

impl FeedlessApp {
    pub(in crate::app::ui) fn player_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        video: &Video,
    ) {
        let available = ui.available_rect_before_wrap();
        let content = content_rect(available, ctx);
        // the scroll area spans the full width like the feed, so its
        // scrollbar sits at the window's right edge; the content stays
        // capped and centered inside it, scrollbar gutter included.
        let inner_width =
            (content.width() - egui::style::ScrollStyle::solid().allocated_width()).max(0.0);
        let left_offset = content.left() - available.left();
        let (same, others) = player_recommendations(&self.videos, video);
        let mut retry = false;
        let mut clicked = None;
        // the whole page scrolls as one area; the player moves with it.
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("player_page")
                .max_rect(available),
            |ui| {
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::ScrollArea::vertical()
                    .id_salt(("player_page", &video.video_id))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .max_height(content.height())
                    .show(ui, |ui| {
                        let inner = egui::Rect::from_min_size(
                            ui.max_rect().min + Vec2::new(left_offset, 0.0),
                            Vec2::new(inner_width, ui.max_rect().height()),
                        );
                        let body = ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("player_content")
                                .max_rect(inner),
                            |ui| {
                                let width = ui.available_width().max(0.0);
                                let left_width = (width - CARD_GAP).max(0.0) * 0.7;
                                let right_width = (width - CARD_GAP - left_width).max(0.0);
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                                    ui.vertical(|ui| {
                                        ui.set_width(left_width);
                                        // gaps below are explicit add_space values.
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let title = ui.painter().layout_job(card_text_job(
                                            &video.title,
                                            left_width,
                                            2,
                                            FONT_HEADING,
                                            ui.visuals().text_color(),
                                        ));
                                        // below the media: 7 pt gap, title, 9 pt gap,
                                        // and the 42 pt channel row; the retry
                                        // button gets its own reserve when shown.
                                        let reserve =
                                            58.0 + if self.error.is_some() { 36.0 } else { 0.0 };
                                        let height = (left_width * 9.0 / 16.0).min(
                                            (content.height() - title.size().y - reserve).max(0.0),
                                        );
                                        let (slot, _) = ui.allocate_exact_size(
                                            Vec2::new(left_width, height),
                                            egui::Sense::hover(),
                                        );
                                        let bounds = egui::Rect::from_center_size(
                                            slot.center(),
                                            Vec2::new(height * 16.0 / 9.0, height),
                                        );
                                        if let Some(state) = &mut self.playback {
                                            state.bounds = Some(bounds);
                                        }
                                        // matches the 8 pt thumbnail radius; the player
                                        // page clips its stage to the same radius
                                        // (square again in fullscreen).
                                        ui.painter().rect_filled(
                                            bounds,
                                            RADIUS_MD,
                                            ui.visuals().panel_fill,
                                        );
                                        if self.playback.as_ref().is_some_and(|state| {
                                            state
                                                .job
                                                .as_ref()
                                                .is_some_and(|job| job.result.is_some())
                                        }) {
                                            ui.scope_builder(
                                                egui::UiBuilder::new().max_rect(bounds),
                                                |ui| {
                                                    ui.centered_and_justified(|ui| {
                                                        ui.spinner();
                                                    });
                                                },
                                            );
                                        }
                                        ui.add_space(7.0);
                                        ui.label(title);
                                        ui.add_space(9.0);
                                        ui.horizontal(|ui| {
                                            let (avatar_rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(AVATAR),
                                                egui::Sense::hover(),
                                            );
                                            let texture =
                                                creator_photo_url(video, &self.subscriptions)
                                                    .and_then(|url| self.images.get(ctx, url));
                                            avatar(
                                                ui,
                                                avatar_rect,
                                                texture.as_ref(),
                                                &video.channel_title,
                                                16.0,
                                            );
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 5.0;
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&video.channel_title)
                                                            .size(16.0)
                                                            .strong(),
                                                    )
                                                    .truncate(),
                                                );
                                                let subscribers = self
                                                    .playback
                                                    .as_ref()
                                                    .and_then(|state| state.subscriber_count)
                                                    .map(|count| {
                                                        format!(
                                                            "{} subscribers",
                                                            abbreviated_count(count)
                                                        )
                                                    });
                                                ui.add(egui::Label::new(
                                                    RichText::new(
                                                        subscribers
                                                            .as_deref()
                                                            .unwrap_or("Subscribers unavailable"),
                                                    )
                                                    .size(FONT_SMALL)
                                                    .weak(),
                                                ));
                                            });
                                        });
                                        if self.error.is_some() {
                                            retry = secondary_button(ui, "Retry playback");
                                        }
                                    });
                                    ui.vertical(|ui| {
                                        ui.set_width(right_width);
                                        ui.spacing_mut().item_spacing.y = CARD_GAP;
                                        for (heading, videos) in
                                            [("Want more?", &same), ("For you", &others)]
                                        {
                                            ui.spacing_mut().item_spacing.y = TITLE_CARD_GAP;
                                            ui.label(section_title(heading));
                                            ui.spacing_mut().item_spacing.y = CARD_GAP;
                                            for other in videos.iter() {
                                                let photo =
                                                    creator_photo_url(other, &self.subscriptions);
                                                if video_card(
                                                    ui,
                                                    other,
                                                    photo,
                                                    &mut self.images,
                                                    right_width,
                                                    watched_fraction_for(
                                                        &self.watch_progress,
                                                        other,
                                                    ),
                                                ) {
                                                    clicked = Some((*other).clone());
                                                }
                                            }
                                        }
                                    });
                                });
                            },
                        );
                        ui.expand_to_include_rect(body.response.rect);
                    });
            },
        );
        if retry {
            self.start_stream(video, ctx);
        }
        if let Some(video) = clicked {
            self.open_video(&video, ctx);
        }
    }
}
