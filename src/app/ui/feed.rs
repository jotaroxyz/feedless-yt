use super::super::{FeedlessApp, Page};
use super::card::{feed_card, CARD_GAP, VIDEO_CARD_METRICS};
use super::widgets::{
    card_text_job, centered, content_rect, empty_state, history_heading_row, hover_visuals,
    section_font, show_all_history_button, with_scroll_hover,
};
use crate::data::model::{FeedOptions, FeedSort, UploadDateFilter, Video};
use crate::design::tokens::{
    CARD_MIN_WIDTH, FONT_HEADING, FONT_SMALL, RADIUS_MD, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XL,
};
use chrono::{Duration, NaiveDate, Utc};
use eframe::egui::{self, Stroke, Vec2};
use std::collections::HashSet;

pub(in crate::app::ui) const FEED_PADDING: f32 = SPACE_XL;
pub(in crate::app::ui) const FEED_HEADING_GAP: f32 = 9.0;
pub(in crate::app::ui) const FEED_CONTROL_HEIGHT: f32 = 28.0;
const FEED_CONTROL_GAP: f32 = SPACE_SM;
const FEED_TOOLBAR_SINGLE_ROW_WIDTH: f32 = 560.0;
const FEED_TOOLBAR_TWO_ROW_WIDTH: f32 = 360.0;
const FEED_CONTROL_FONT: f32 = 13.0;
const FEED_DATE_SLIDER_HEIGHT: f32 = 54.0;
const FEED_DATE_SLIDER_INSET: f32 = 10.0;
const FEED_DATE_SLIDER_TRACK_OFFSET: f32 = 29.0;
const FEED_DATE_SLIDER_LABEL_TOP: f32 = 40.0;
const FEED_DATE_SLIDER_HANDLE_HIT: f32 = 20.0;
const FEED_DATE_SLIDER_HANDLE_RADIUS: f32 = 6.5;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum FeedDateSliderHandle {
    #[default]
    From,
    To,
}

pub(in crate::app::ui) fn feed_toolbar_rows(available: f32) -> usize {
    if available >= FEED_TOOLBAR_SINGLE_ROW_WIDTH {
        1
    } else if available >= FEED_TOOLBAR_TWO_ROW_WIDTH {
        2
    } else {
        3
    }
}

pub(in crate::app::ui) fn feed_toolbar_height(available: f32) -> f32 {
    let rows = feed_toolbar_rows(available) as f32;
    rows * FEED_CONTROL_HEIGHT + (rows - 1.0) * FEED_CONTROL_GAP
}

pub(in crate::app::ui) fn grid_layout(available: f32) -> (usize, f32) {
    let columns =
        (((available + CARD_GAP) / (CARD_MIN_WIDTH + CARD_GAP)).floor() as usize).clamp(1, 4);
    (
        columns,
        ((available - CARD_GAP * (columns - 1) as f32) / columns as f32).max(0.0),
    )
}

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
        match self.page {
            Page::Player => {
                if let Some(video) = self.playing().cloned() {
                    self.player_page(ui, ctx, &video);
                    return;
                }
                self.page = Page::Feed;
            }
            Page::History => {
                self.watch_history_page(ui, ctx);
                return;
            }
            _ => {}
        }
        let rect = ui.available_rect_before_wrap();
        ui.scope_builder(
            egui::UiBuilder::new().id_salt("feed").max_rect(rect),
            |ui| {
                self.feed_grid(ui, ctx);
            },
        );
    }

    pub(in crate::app::ui) fn history_videos(&self) -> Vec<Video> {
        self.workspace
            .watch_history
            .iter()
            .map(|watched| {
                self.workspace
                    .videos
                    .iter()
                    .find(|video| video.video_id == watched.video_id)
                    .unwrap_or(watched)
                    .clone()
            })
            .collect()
    }

    fn clear_watch_history(&mut self, ctx: &egui::Context) {
        self.workspace.clear_watch_history();
        self.persist_cache();
        ctx.request_repaint();
    }

    pub(in crate::app::ui) fn feed_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut clicked = None;
        let mut show_full_history = false;
        let mut clear_history = false;
        let frame = FeedFrame::begin(ui, ctx);
        let FeedFrame {
            columns,
            width,
            content_width: available_width,
            ..
        } = frame;
        let history_videos = self.history_videos();
        let history_ids: HashSet<_> = self
            .workspace
            .watch_history
            .iter()
            .map(|watched| watched.video_id.as_str())
            .collect();
        let (since, until) = self.workspace.feed_options.date_bounds(Utc::now());
        let mut feed_indices: Vec<usize> = self
            .workspace
            .videos
            .iter()
            .enumerate()
            .filter(|(_, video)| {
                !history_ids.contains(video.video_id.as_str())
                    && self.workspace.feed_options.includes(video, since, until)
            })
            .map(|(index, _)| index)
            .collect();
        feed_indices.sort_by(|&left, &right| {
            self.workspace
                .feed_options
                .sort
                .compare(&self.workspace.videos[left], &self.workspace.videos[right])
        });
        let filtered = self.workspace.feed_options.filtered();
        let rows = if self.workspace.selected_channels.is_empty() {
            0
        } else {
            feed_indices.len().div_ceil(columns)
        };
        let card_height = VIDEO_CARD_METRICS.height(ctx, width);
        let has_history = !history_videos.is_empty();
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
        let headings_height = feed_heading.size().y
            + if has_history {
                history_heading.size().y
            } else {
                0.0
            };
        let toolbar_height = feed_toolbar_height(available_width);
        let prefix = FEED_PADDING
            + headings_height
            + if has_history {
                card_height + 2.0 * CARD_GAP
            } else {
                0.0
            }
            + FEED_HEADING_GAP
            + toolbar_height
            + CARD_GAP;
        let pitch = card_height + CARD_GAP;
        let height = prefix + (rows as f32 * pitch - CARD_GAP).max(0.0) + FEED_PADDING;
        let scroll_id = ui.make_persistent_id(egui::Id::new("scroll_area"));
        let card_size = Vec2::new(width, card_height);
        let resized = ui.data_mut(|data| {
            let previous =
                data.get_temp_mut_or_insert_with(scroll_id.with("card_size"), || card_size);
            std::mem::replace(previous, card_size) != card_size
        });
        if resized {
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
                                if history_heading_row(ui, history_heading.clone()) {
                                    clear_history = true;
                                }
                                let history_bottom = FEED_PADDING
                                    + history_heading.size().y
                                    + card_height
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
                                            if feed_card(
                                                ui,
                                                video,
                                                &self.workspace,
                                                &mut self.images,
                                                width,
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
                                    ui.allocate_space(Vec2::new(available_width, card_height));
                                }
                            }
                            ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                            ui.label(feed_heading.clone());
                            ui.spacing_mut().item_spacing.y = CARD_GAP;
                            self.feed_toolbar(ui, available_width);
                            if self.workspace.selected_channels.is_empty() {
                                empty_state(
                                    ui,
                                    "Choose channels to shape your feed.",
                                    "Open Settings from your profile to get started.",
                                );
                                return;
                            }
                            if self.busy() && self.workspace.videos.is_empty() {
                                centered(ui, |ui| {
                                    ui.add_space(SPACE_XL);
                                    ui.spinner();
                                    ui.label("Loading your selected channels…");
                                });
                                return;
                            }
                            if feed_indices.is_empty() {
                                if filtered && !self.workspace.videos.is_empty() {
                                    empty_state(
                                        ui,
                                        "No videos match your filters.",
                                        "Adjust the feed filters above to see more.",
                                    );
                                } else if !has_history {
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
                            egui::Grid::new("video_grid")
                                .num_columns(columns)
                                .start_row(range.start)
                                .spacing(Vec2::splat(CARD_GAP))
                                .show(ui, |ui| {
                                    let end = (range.end * columns).min(feed_indices.len());
                                    for (index, &video_index) in
                                        feed_indices[range.start * columns..end].iter().enumerate()
                                    {
                                        let video = &self.workspace.videos[video_index];
                                        if feed_card(
                                            ui,
                                            video,
                                            &self.workspace,
                                            &mut self.images,
                                            width,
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
            ctx.request_discard("empty feed scroll offset out of bounds");
        }
        frame.finish(ui);
        if let Some(video) = clicked {
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
        if clear_history {
            self.clear_watch_history(ctx);
        }
        if show_full_history {
            self.page = Page::History;
            ctx.request_repaint();
        }
    }

    fn feed_toolbar(&mut self, ui: &mut egui::Ui, available: f32) {
        let height = feed_toolbar_height(available);
        ui.allocate_ui_with_layout(
            Vec2::new(available, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_size(Vec2::new(available, height));
                ui.spacing_mut().item_spacing = Vec2::splat(FEED_CONTROL_GAP);
                match feed_toolbar_rows(available) {
                    1 => {
                        let width = ((available - 2.0 * FEED_CONTROL_GAP) / 3.0).max(0.0);
                        ui.horizontal(|ui| {
                            self.feed_sort_control(ui, width);
                            self.feed_channel_control(ui, width);
                            self.feed_date_control(ui, width);
                        });
                    }
                    2 => {
                        let width = ((available - FEED_CONTROL_GAP) / 2.0).max(0.0);
                        ui.horizontal(|ui| {
                            self.feed_sort_control(ui, width);
                            self.feed_date_control(ui, width);
                        });
                        ui.horizontal(|ui| {
                            self.feed_channel_control(ui, available);
                        });
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            self.feed_sort_control(ui, available);
                        });
                        ui.horizontal(|ui| {
                            self.feed_channel_control(ui, available);
                        });
                        ui.horizontal(|ui| {
                            self.feed_date_control(ui, available);
                        });
                    }
                }
            },
        );
    }

    fn feed_sort_control(&mut self, ui: &mut egui::Ui, width: f32) {
        let current = self.workspace.feed_options.sort;
        let text = format!("Sort: {}", current.label());
        let response = feed_trigger(ui, "feed_sort", &text, width);
        let popup_id = ui.make_persistent_id("feed_sort_popup");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup_id));
        }
        let mut chosen = None;
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width(feed_popup_width(ui, width, 200.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                for sort in FeedSort::ALL {
                    if feed_menu_option(
                        ui,
                        egui::Id::new(("feed_sort_option", sort)),
                        sort.label(),
                        current == sort,
                    ) {
                        chosen = Some(sort);
                    }
                }
            },
        );
        if let Some(sort) = chosen {
            self.workspace.feed_options.sort = sort;
            ui.memory_mut(|memory| memory.close_popup());
        }
    }

    fn feed_channel_control(&mut self, ui: &mut egui::Ui, width: f32) {
        let channels = self.workspace.feed_channels();
        let excluded = &self.workspace.feed_options.excluded_channels;
        let included: Vec<&str> = channels
            .iter()
            .filter(|(channel_id, _)| !excluded.contains(channel_id))
            .map(|(_, title)| title.as_str())
            .collect();
        let value = if channels.is_empty() || excluded.is_empty() {
            "All".to_owned()
        } else if included.is_empty() {
            "None".to_owned()
        } else if included.len() == 1 {
            included[0].to_owned()
        } else {
            format!("{} of {}", included.len(), channels.len())
        };
        let text = format!("Channels: {value}");
        let response = feed_trigger(ui, "feed_channels", &text, width);
        let popup_id = ui.make_persistent_id("feed_channels_popup");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup_id));
        }
        let mut show_all = false;
        let mut toggled = None;
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width(feed_popup_width(ui, width, 240.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                if feed_channel_option(
                    ui,
                    egui::Id::new("feed_channel_all"),
                    "All channels",
                    self.workspace.feed_options.excluded_channels.is_empty(),
                ) {
                    show_all = true;
                }
                if !channels.is_empty() {
                    egui::ScrollArea::vertical()
                        .id_salt("feed_channel_list")
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for (channel_id, title) in &channels {
                                let included = !self
                                    .workspace
                                    .feed_options
                                    .excluded_channels
                                    .contains(channel_id);
                                if feed_channel_option(
                                    ui,
                                    egui::Id::new(("feed_channel_filter", channel_id)),
                                    title,
                                    included,
                                ) {
                                    toggled = Some(channel_id.clone());
                                }
                            }
                        });
                }
            },
        );
        if show_all {
            self.workspace.feed_options.excluded_channels.clear();
        }
        if let Some(channel_id) = toggled {
            let excluded = &mut self.workspace.feed_options.excluded_channels;
            if !excluded.remove(&channel_id) {
                excluded.insert(channel_id);
            }
        }
    }

    fn feed_date_control(&mut self, ui: &mut egui::Ui, width: f32) {
        let current = self.workspace.feed_options.upload_date;
        let domain = feed_date_domain(&self.workspace.videos);
        let text = format!("Upload date: {}", current.label());
        let response = feed_trigger(ui, "feed_date", &text, width);
        let popup_id = ui.make_persistent_id("feed_date_popup");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup_id));
        }
        let mut chosen = None;
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width(feed_popup_width(ui, width, 240.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                for filter in UploadDateFilter::ALL {
                    if feed_menu_option(
                        ui,
                        egui::Id::new(("feed_date_option", filter)),
                        filter.label(),
                        current == filter,
                    ) {
                        chosen = Some(filter);
                    }
                }
                if self.workspace.feed_options.upload_date == UploadDateFilter::Custom {
                    ui.add_space(SPACE_SM);
                    ui.separator();
                    match domain {
                        Some((from_day, to_day)) => feed_date_range_slider(
                            ui,
                            from_day,
                            to_day,
                            &mut self.workspace.feed_options,
                        ),
                        None => {
                            ui.weak("No upload dates yet.");
                        }
                    }
                }
            },
        );
        if let Some(filter) = chosen {
            self.workspace.feed_options.upload_date = filter;
            if filter != UploadDateFilter::Custom {
                ui.memory_mut(|memory| memory.close_popup());
            }
        }
    }

    pub(in crate::app::ui) fn watch_history_page(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        let mut clicked = None;
        let mut clear_history = false;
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
        with_scroll_hover(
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
                                if history_heading_row(ui, heading.clone()) {
                                    clear_history = true;
                                }
                                ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                                if history.is_empty() {
                                    ui.add_space(CARD_GAP);
                                    empty_state(ui, "No videos watched yet.", "");
                                    return;
                                }
                                egui::Grid::new("watch_history_grid")
                                    .num_columns(columns)
                                    .spacing(Vec2::splat(CARD_GAP))
                                    .show(ui, |ui| {
                                        for (index, video) in history.iter().enumerate() {
                                            if feed_card(
                                                ui,
                                                video,
                                                &self.workspace,
                                                &mut self.images,
                                                width,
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
        if clear_history {
            self.clear_watch_history(ctx);
        }
        if let Some(video) = clicked {
            self.page = Page::Feed;
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
    }
}

fn feed_date_domain(videos: &[Video]) -> Option<(NaiveDate, NaiveDate)> {
    videos.iter().fold(None, |range, video| {
        let date = video.published_at.date_naive();
        Some(match range {
            None => (date, date),
            Some((from, to)) => (from.min(date), to.max(date)),
        })
    })
}

fn feed_date_range_slider(
    ui: &mut egui::Ui,
    domain_from: NaiveDate,
    domain_to: NaiveDate,
    options: &mut FeedOptions,
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(width, FEED_DATE_SLIDER_HEIGHT),
        egui::Sense::hover(),
    );
    let _ = ui.interact(
        rect,
        egui::Id::new("feed_date_slider"),
        egui::Sense::hover(),
    );
    let clamped_from = options
        .custom_from
        .map(|date| date.clamp(domain_from, domain_to));
    let clamped_to = options
        .custom_to
        .map(|date| date.clamp(domain_from, domain_to));
    if clamped_from != options.custom_from {
        options.custom_from = clamped_from;
    }
    if clamped_to != options.custom_to {
        options.custom_to = clamped_to;
    }
    if options
        .custom_from
        .zip(options.custom_to)
        .is_some_and(|(from, to)| from > to)
    {
        options.custom_from = options.custom_to;
    }
    if options.custom_from == Some(domain_from) {
        options.custom_from = None;
    }
    if options.custom_to == Some(domain_to) {
        options.custom_to = None;
    }
    let from_day = options.custom_from.unwrap_or(domain_from);
    let to_day = options.custom_to.unwrap_or(domain_to);
    let total_days = (domain_to - domain_from).num_days().max(0);
    let track_left = rect.left() + FEED_DATE_SLIDER_INSET;
    let track_right = rect.right() - FEED_DATE_SLIDER_INSET;
    let track_y = rect.top() + FEED_DATE_SLIDER_TRACK_OFFSET;
    let x_for = |day: NaiveDate| {
        if total_days == 0 {
            return rect.center().x;
        }
        let fraction = (day - domain_from).num_days() as f32 / total_days as f32;
        track_left + fraction * (track_right - track_left)
    };
    let day_at = |x: f32| {
        if total_days == 0 {
            return domain_from;
        }
        let fraction = ((x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
        domain_from + Duration::days((fraction * total_days as f32).round() as i64)
    };
    let hit_size = Vec2::new(FEED_DATE_SLIDER_HANDLE_HIT, 28.0);
    let from_center = egui::pos2(x_for(from_day), track_y);
    let to_center = egui::pos2(x_for(to_day), track_y);
    let from_response = ui.interact(
        egui::Rect::from_center_size(from_center, hit_size),
        egui::Id::new("feed_date_slider_from"),
        egui::Sense::click_and_drag(),
    );
    let to_response = ui.interact(
        egui::Rect::from_center_size(to_center, hit_size),
        egui::Id::new("feed_date_slider_to"),
        egui::Sense::click_and_drag(),
    );
    let mut new_from = from_day;
    let mut new_to = to_day;
    let drag_id = ui.make_persistent_id("feed_date_slider_drag");
    let pointer_down = ui.input(|input| input.pointer.primary_down());
    let stored = if pointer_down {
        ui.data(|data| data.get_temp::<FeedDateSliderHandle>(drag_id))
    } else {
        None
    };
    let from_active = from_response.dragged() || from_response.clicked();
    let to_active = to_response.dragged() || to_response.clicked();
    let active = stored.or_else(|| {
        if !from_active && !to_active {
            return None;
        }
        if from_day == to_day {
            let pos = to_response
                .interact_pointer_pos()
                .or_else(|| from_response.interact_pointer_pos())?;
            Some(if pos.x > from_center.x {
                FeedDateSliderHandle::To
            } else {
                FeedDateSliderHandle::From
            })
        } else if to_active {
            Some(FeedDateSliderHandle::To)
        } else {
            Some(FeedDateSliderHandle::From)
        }
    });
    if let Some(active) = active {
        let pos = match active {
            FeedDateSliderHandle::From => from_response
                .interact_pointer_pos()
                .or_else(|| to_response.interact_pointer_pos()),
            FeedDateSliderHandle::To => to_response
                .interact_pointer_pos()
                .or_else(|| from_response.interact_pointer_pos()),
        };
        if let Some(pos) = pos {
            match active {
                FeedDateSliderHandle::From => {
                    new_from = day_at(pos.x).min(to_day);
                }
                FeedDateSliderHandle::To => {
                    new_to = day_at(pos.x).max(from_day);
                }
            }
        }
        if pointer_down {
            ui.data_mut(|data| data.insert_temp(drag_id, active));
        }
    } else {
        ui.data_mut(|data| data.remove_temp::<FeedDateSliderHandle>(drag_id));
    }
    if new_from != from_day {
        options.custom_from = (new_from != domain_from).then_some(new_from);
    }
    if new_to != to_day {
        options.custom_to = (new_to != domain_to).then_some(new_to);
    }
    let from_day = options.custom_from.unwrap_or(domain_from);
    let to_day = options.custom_to.unwrap_or(domain_to);
    let from_center = egui::pos2(x_for(from_day), track_y);
    let to_center = egui::pos2(x_for(to_day), track_y);
    let painter = ui.painter();
    let track_rect = |left: f32, right: f32| {
        egui::Rect::from_min_max(
            egui::pos2(left, track_y - 2.0),
            egui::pos2(right.max(left), track_y + 2.0),
        )
    };
    painter.rect_filled(
        track_rect(track_left, track_right),
        2.0,
        ui.visuals().widgets.inactive.bg_fill,
    );
    painter.rect_filled(
        track_rect(from_center.x, to_center.x),
        2.0,
        ui.visuals().selection.bg_fill,
    );
    for (response, center) in [(&from_response, from_center), (&to_response, to_center)] {
        let radius = if response.hovered() || response.dragged() {
            FEED_DATE_SLIDER_HANDLE_RADIUS + 1.0
        } else {
            FEED_DATE_SLIDER_HANDLE_RADIUS
        };
        painter.circle_filled(center, radius, ui.visuals().selection.bg_fill);
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(1.0_f32, ui.visuals().selection.stroke.color),
        );
        if response.has_focus() {
            painter.circle_stroke(
                center,
                radius + 2.5,
                Stroke::new(1.5_f32, ui.visuals().hyperlink_color),
            );
        }
    }
    let summary = format!(
        "{} – {}",
        from_day.format("%Y-%m-%d"),
        to_day.format("%Y-%m-%d")
    );
    let summary = painter.layout_job(card_text_job(
        &summary,
        width,
        1,
        FONT_SMALL,
        ui.visuals().text_color(),
    ));
    painter.galley(
        egui::pos2(rect.left(), rect.top()),
        summary,
        ui.visuals().text_color(),
    );
    let label_font = egui::FontId::proportional(FONT_SMALL);
    let label_y = rect.top() + FEED_DATE_SLIDER_LABEL_TOP;
    painter.text(
        egui::pos2(rect.left(), label_y),
        egui::Align2::LEFT_TOP,
        domain_from.format("%Y-%m-%d").to_string(),
        label_font.clone(),
        ui.visuals().weak_text_color(),
    );
    painter.text(
        egui::pos2(rect.right(), label_y),
        egui::Align2::RIGHT_TOP,
        domain_to.format("%Y-%m-%d").to_string(),
        label_font,
        ui.visuals().weak_text_color(),
    );
    let from_offset = (from_day - domain_from).num_days();
    let to_offset = (to_day - domain_from).num_days();
    from_response.widget_info(|| {
        egui::WidgetInfo::slider(
            ui.is_enabled(),
            from_offset as f64,
            format!("From {}", from_day.format("%Y-%m-%d")),
        )
    });
    to_response.widget_info(|| {
        egui::WidgetInfo::slider(
            ui.is_enabled(),
            to_offset as f64,
            format!("To {}", to_day.format("%Y-%m-%d")),
        )
    });
    let from_response = from_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let to_response = to_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let _ = (from_response, to_response);
}

fn feed_popup_width(ui: &egui::Ui, trigger_width: f32, preferred: f32) -> f32 {
    preferred
        .max(trigger_width)
        .min((ui.ctx().screen_rect().width() - 32.0).max(120.0))
}

fn feed_trigger(ui: &mut egui::Ui, id: &'static str, text: &str, width: f32) -> egui::Response {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, FEED_CONTROL_HEIGHT), egui::Sense::hover());
    let response = ui.interact(
        rect,
        egui::Id::new(id),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), text)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        let visuals = hover_visuals(ui, &response);
        let stroke = if response.has_focus() {
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color)
        } else {
            visuals.bg_stroke
        };
        ui.painter()
            .rect(rect, RADIUS_MD, visuals.weak_bg_fill, stroke);
        let text_width = (width - 2.0 * SPACE_MD - 12.0).max(0.0);
        let galley = ui.painter().layout_job(card_text_job(
            text,
            text_width,
            1,
            FEED_CONTROL_FONT,
            ui.visuals().text_color(),
        ));
        let text_pos = egui::pos2(
            rect.left() + SPACE_MD,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter()
            .galley(text_pos, galley, ui.visuals().text_color());
        let center = egui::pos2(rect.right() - SPACE_MD - 4.0, rect.center().y);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                center + Vec2::new(-4.0, -2.5),
                center + Vec2::new(4.0, -2.5),
                center + Vec2::new(0.0, 2.5),
            ],
            ui.visuals().weak_text_color(),
            Stroke::NONE,
        ));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn feed_menu_option(ui: &mut egui::Ui, id: egui::Id, label: &str, selected: bool) -> bool {
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(Vec2::new(width, FEED_CONTROL_HEIGHT));
    let response = ui.interact(
        rect,
        id,
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            ui.visuals().selection.bg_fill.gamma_multiply(0.22)
        } else if response.hovered() || response.is_pointer_button_down_on() {
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        if fill != egui::Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, RADIUS_SM, fill);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                RADIUS_SM,
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
            );
        }
        let color = if selected {
            ui.visuals().hyperlink_color
        } else {
            ui.visuals().text_color()
        };
        let galley = ui.painter().layout_job(card_text_job(
            label,
            (width - 2.0 * SPACE_MD).max(0.0),
            1,
            FEED_CONTROL_FONT,
            color,
        ));
        ui.painter().galley(
            egui::pos2(
                rect.left() + SPACE_MD,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }
    response.clicked()
}

fn feed_channel_option(ui: &mut egui::Ui, id: egui::Id, label: &str, included: bool) -> bool {
    let width = ui.available_width();
    let (_, rect) = ui.allocate_space(Vec2::new(width, FEED_CONTROL_HEIGHT));
    let response = ui.interact(
        rect,
        id,
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), included, label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        if response.hovered() || response.is_pointer_button_down_on() {
            ui.painter()
                .rect_filled(rect, RADIUS_SM, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                RADIUS_SM,
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
            );
        }
        let check = egui::Rect::from_min_size(
            egui::pos2(rect.left() + SPACE_MD, rect.center().y - 7.0),
            Vec2::splat(14.0),
        );
        let (fill, border) = if included {
            (
                ui.visuals().hyperlink_color,
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
            )
        } else {
            (
                egui::Color32::TRANSPARENT,
                Stroke::new(1.0_f32, ui.visuals().weak_text_color()),
            )
        };
        ui.painter().rect(check, 3.0, fill, border);
        if included {
            let stroke = Stroke::new(1.5_f32, ui.visuals().selection.stroke.color);
            ui.painter().line_segment(
                [
                    egui::pos2(check.left() + 3.0, check.center().y),
                    egui::pos2(check.left() + 5.8, check.bottom() - 3.8),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    egui::pos2(check.left() + 5.8, check.bottom() - 3.8),
                    egui::pos2(check.right() - 3.0, check.top() + 4.0),
                ],
                stroke,
            );
        }
        let text_left = rect.left() + SPACE_MD + 20.0;
        let galley = ui.painter().layout_job(card_text_job(
            label,
            (rect.right() - SPACE_MD - text_left).max(0.0),
            1,
            FEED_CONTROL_FONT,
            ui.visuals().text_color(),
        ));
        ui.painter().galley(
            egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
            galley,
            ui.visuals().text_color(),
        );
    }
    response.clicked()
}
