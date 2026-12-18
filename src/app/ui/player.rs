use super::super::format::abbreviated_count;
use super::super::FeedlessApp;
use super::card::{feed_card, CARD_GAP};
use super::feed::{grid_layout, FEED_PADDING};
use super::widgets::{avatar, card_text_job, content_rect, secondary_button, section_title};
use crate::app::format::creator_photo_url;
use crate::data::model::Video;
use crate::design::tokens::{AVATAR, FONT_HEADING, FONT_SMALL, RADIUS_MD};
use eframe::egui::{self, RichText, Vec2};

pub(in crate::app::ui) const WANT_MORE_LIMIT: usize = 2;
pub(in crate::app::ui) const FOR_YOU_LIMIT: usize = 10;
pub(in crate::app::ui) const TITLE_CARD_GAP: f32 = 9.0;

const TITLE_GAP: f32 = 7.0;
const CHANNEL_GAP: f32 = 9.0;
const CHANNEL_ROW_GAP: f32 = 5.0;
const DETAIL_RESERVE: f32 = 58.0;
const ERROR_RESERVE: f32 = 36.0;
const TITLE_ROWS: usize = 2;
const LEFT_SHARE: f32 = 0.7;
const MEDIA_ASPECT: (f32, f32) = (16.0, 9.0);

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
        let inner_width = (content.width()
            - egui::style::ScrollStyle::solid().allocated_width()
            - 2.0 * FEED_PADDING)
            .max(0.0);
        let left_offset = content.left() - available.left() + FEED_PADDING;
        let (same, others) = player_recommendations(&self.workspace.videos, video);
        let mut retry = false;
        let mut clicked = None;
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
                            ui.max_rect().min + Vec2::new(left_offset, FEED_PADDING),
                            Vec2::new(inner_width, ui.max_rect().height()),
                        );
                        let body = ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("player_content")
                                .max_rect(inner),
                            |ui| {
                                let width = ui.available_width().max(0.0);
                                let left_width = (width - CARD_GAP).max(0.0) * LEFT_SHARE;
                                let right_width = (width - CARD_GAP - left_width).max(0.0);
                                ui.spacing_mut().item_spacing.y = CARD_GAP;
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                                    ui.vertical(|ui| {
                                        ui.set_width(left_width);
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let title = ui.painter().layout_job(card_text_job(
                                            &video.title,
                                            left_width,
                                            TITLE_ROWS,
                                            FONT_HEADING,
                                            ui.visuals().text_color(),
                                        ));
                                        let reserve = DETAIL_RESERVE
                                            + if self.error.is_some() {
                                                ERROR_RESERVE
                                            } else {
                                                0.0
                                            };
                                        let height = (left_width * MEDIA_ASPECT.1 / MEDIA_ASPECT.0)
                                            .min(
                                                (content.height()
                                                    - 2.0 * FEED_PADDING
                                                    - title.size().y
                                                    - reserve)
                                                    .max(0.0),
                                            );
                                        let (slot, _) = ui.allocate_exact_size(
                                            Vec2::new(left_width, height),
                                            egui::Sense::hover(),
                                        );
                                        let bounds = egui::Rect::from_center_size(
                                            slot.center(),
                                            Vec2::new(
                                                height * MEDIA_ASPECT.0 / MEDIA_ASPECT.1,
                                                height,
                                            ),
                                        );
                                        if let Some(state) = &mut self.playback {
                                            state.bounds = Some(bounds);
                                        }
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
                                        ui.add_space(TITLE_GAP);
                                        ui.label(title);
                                        ui.add_space(CHANNEL_GAP);
                                        ui.horizontal(|ui| {
                                            let (avatar_rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(AVATAR),
                                                egui::Sense::hover(),
                                            );
                                            let texture = creator_photo_url(
                                                video,
                                                &self.workspace.subscriptions,
                                            )
                                            .and_then(|url| self.images.get(ctx, url));
                                            avatar(
                                                ui,
                                                avatar_rect,
                                                texture.as_ref(),
                                                &video.channel_title,
                                                16.0,
                                            );
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = CHANNEL_ROW_GAP;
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
                                        ui.spacing_mut().item_spacing.y = TITLE_CARD_GAP;
                                        ui.label(section_title("Want more?"));
                                        ui.spacing_mut().item_spacing.y = CARD_GAP;
                                        for other in same.iter() {
                                            if feed_card(
                                                ui,
                                                other,
                                                &self.workspace,
                                                &mut self.images,
                                                right_width,
                                            ) {
                                                clicked = Some((*other).clone());
                                            }
                                        }
                                    });
                                });
                                ui.spacing_mut().item_spacing.y = TITLE_CARD_GAP;
                                ui.label(section_title("For you"));
                                if !others.is_empty() {
                                    let (columns, card_width) = grid_layout(width);
                                    let grid_state =
                                        ui.make_persistent_id(egui::Id::new("player_for_you_grid"));
                                    let resized = ui.data_mut(|data| {
                                        let previous = data
                                            .get_temp_mut_or_insert_with(grid_state, || card_width);
                                        std::mem::replace(previous, card_width) != card_width
                                    });
                                    if resized {
                                        ctx.request_discard("player card size changed");
                                    }
                                    egui::Grid::new("player_for_you_grid")
                                        .num_columns(columns)
                                        .spacing(Vec2::splat(CARD_GAP))
                                        .show(ui, |ui| {
                                            for (index, other) in others.iter().enumerate() {
                                                if feed_card(
                                                    ui,
                                                    other,
                                                    &self.workspace,
                                                    &mut self.images,
                                                    card_width,
                                                ) {
                                                    clicked = Some((*other).clone());
                                                }
                                                if (index + 1) % columns == 0 {
                                                    ui.end_row();
                                                }
                                            }
                                        });
                                }
                            },
                        );
                        ui.expand_to_include_rect(body.response.rect.expand(FEED_PADDING));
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
