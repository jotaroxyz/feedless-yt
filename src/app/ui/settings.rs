use super::super::time_limit::{
    DEFAULT_TIME_LIMIT_MINUTES, MAX_TIME_LIMIT_MINUTES, MIN_TIME_LIMIT_MINUTES,
};
use super::super::FeedlessApp;
use super::icons::settings_close_button;
use super::widgets::{
    avatar, card_text_job, hover_amount, hover_visuals, section_group_title, section_title,
    status_alerts, with_scroll_hover,
};
use crate::data::model::Subscription;
use crate::design::images;
use crate::design::theme::Theme;
use crate::design::tokens::{
    MOTION_HOVER, MOTION_SETTINGS_FADE, RADIUS_SM, SETTINGS_MAX_HEIGHT, SETTINGS_MAX_WIDTH,
    SPACE_MD, SPACE_SM,
};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

const CHANNEL_ROW_HEIGHT: f32 = 48.0;
const CHANNEL_AVATAR: f32 = 32.0;
const CHANNEL_INITIALS: f32 = 13.0;
const SWATCH_SIZE: f32 = 44.0;
const SWATCH_RADIUS: f32 = 16.0;
const SWATCH_RING: f32 = 19.0;
const SWATCH_FOCUS: f32 = 21.0;
const SWITCH_WIDTH: f32 = 44.0;
const SWITCH_HEIGHT: f32 = 24.0;
const SWITCH_RADIUS: f32 = 12.0;
const SWITCH_KNOB: f32 = 9.0;
const SETTINGS_LIST_MAX_HEIGHT: f32 = 240.0;
const SETTINGS_LIST_MIN_HEIGHT: f32 = 48.0;
const SETTINGS_HEADING_HEIGHT: f32 = 32.0;
const SETTINGS_TITLE_WIDTH: f32 = 64.0;
const TIME_LIMIT_FIELD_WIDTH: f32 = 64.0;

pub(in crate::app::ui) fn settings_window_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::window(style).inner_margin(style.spacing.window_margin * 3.0)
}

pub(in crate::app::ui) fn settings_channel_row(
    ui: &mut egui::Ui,
    channel: &Subscription,
    images: &mut images::ImageCache,
    selected: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), CHANNEL_ROW_HEIGHT));
    let response = ui
        .interact(
            rect,
            egui::Id::new(("settings_channel", &channel.channel_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let label = format!(
        "Move {} to {} channels",
        channel.title,
        if selected { "available" } else { "selected" },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        let visuals = hover_visuals(ui, &response);
        ui.painter().rect(
            rect,
            RADIUS_SM,
            visuals.weak_bg_fill.lerp_to_gamma(
                Color32::BLACK,
                if ui.visuals().dark_mode { 0.45 } else { 0.08 },
            ),
            Stroke::NONE,
        );
        let avatar_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 24.0, rect.center().y),
            Vec2::splat(CHANNEL_AVATAR),
        );
        let texture = channel
            .thumbnail_url
            .as_deref()
            .and_then(|url| images.get(ui.ctx(), url));
        avatar(
            ui,
            avatar_rect,
            texture.as_ref(),
            &channel.title,
            CHANNEL_INITIALS,
        );
        let mut text = card_text_job(
            &channel.title,
            (rect.width() - 56.0).max(0.0),
            1,
            15.0,
            ui.visuals().text_color(),
        );
        if response.has_focus() {
            text.sections[0].format.underline = Stroke::new(1.0_f32, ui.visuals().text_color());
        }
        let text = ui.painter().layout_job(text);
        ui.painter().galley(
            egui::pos2(rect.left() + 48.0, rect.center().y - text.size().y / 2.0),
            text,
            ui.visuals().text_color(),
        );
    }
    response.on_hover_text(label)
}

pub(in crate::app::ui) fn theme_swatch(
    ui: &mut egui::Ui,
    theme: Theme,
    selected: bool,
) -> egui::Response {
    let palette = theme.palette();
    let (_, rect) = ui.allocate_space(Vec2::splat(SWATCH_SIZE));
    let response = ui
        .interact(rect, egui::Id::new(("theme", theme)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let label = format!("{} theme", palette.name);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            ui.is_enabled(),
            selected,
            &label,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let amount = hover_amount(ui, response.id, response.hovered());
    let center = rect.center();
    ui.painter()
        .circle_filled(center, SWATCH_RADIUS, palette.background);
    let half = (0..=24)
        .map(|step| {
            center + Vec2::angled(step as f32 * std::f32::consts::PI / 24.0) * SWATCH_RADIUS
        })
        .collect();
    ui.painter().add(egui::Shape::convex_polygon(
        half,
        palette.accent,
        Stroke::NONE,
    ));
    ui.painter().circle_stroke(
        center,
        SWATCH_RADIUS,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    if selected || amount > 0.0 || response.is_pointer_button_down_on() {
        ui.painter().circle_stroke(
            center,
            SWATCH_RING,
            Stroke::new(
                if selected { 2.0_f32 } else { 1.0_f32 },
                ui.visuals().hyperlink_color.gamma_multiply(
                    if selected || response.is_pointer_button_down_on() {
                        1.0
                    } else {
                        amount
                    },
                ),
            ),
        );
    }
    let description = if selected {
        format!("{label} (selected)")
    } else {
        label
    };
    if response.has_focus() {
        ui.painter().circle_stroke(
            center,
            SWATCH_FOCUS,
            Stroke::new(1.0_f32, ui.visuals().text_color()),
        );
        response.show_tooltip_text(description);
        response
    } else {
        response.on_hover_text(description)
    }
}

pub(in crate::app::ui) fn compact_toggle(
    ui: &mut egui::Ui,
    id: &'static str,
    enabled: bool,
    label: &str,
) -> egui::Response {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(SWITCH_WIDTH, SWITCH_HEIGHT), egui::Sense::hover());
    let id = egui::Id::new(id);
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), enabled, label)
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = &ui.visuals().widgets.inactive;
    let fill = if enabled {
        ui.visuals().hyperlink_color
    } else {
        visuals.bg_fill
    };
    let fill = if ui.is_enabled() {
        fill
    } else {
        fill.gamma_multiply(0.5)
    };
    ui.painter()
        .rect(rect, SWITCH_RADIUS, fill, visuals.bg_stroke);
    let progress = ui
        .ctx()
        .animate_bool_with_time(id.with("knob"), enabled, MOTION_HOVER);
    let eased = egui::emath::easing::quadratic_in_out(progress);
    let knob_x = egui::lerp(
        (rect.left() + SWITCH_RADIUS)..=(rect.right() - SWITCH_RADIUS),
        eased,
    );
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        SWITCH_KNOB,
        Color32::WHITE,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            SWITCH_RADIUS + 2.0,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
    response.on_hover_text(label)
}

fn switch_row(ui: &mut egui::Ui, id: &'static str, enabled: bool, label: &str) -> egui::Response {
    let max_text_width = (ui.available_width() - SWITCH_WIDTH - SPACE_SM).max(1.0);
    let title = egui::WidgetText::from(section_group_title(label)).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        max_text_width,
        egui::FontSelection::Default,
    );
    let height = title.size().y.max(SWITCH_HEIGHT);
    let row = Vec2::new(ui.available_width(), height);
    ui.allocate_ui_with_layout(
        row,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            ui.label(title);
            compact_toggle(ui, id, enabled, label)
        },
    )
    .inner
}

impl FeedlessApp {
    pub(crate) fn settings_animation(&mut self, ctx: &egui::Context) {
        let id = egui::Id::new("settings_visibility");
        let pass = ctx.cumulative_pass_nr();
        let previous_pass = ctx.data_mut(|data| {
            let previous = data.get_temp::<u64>(id);
            data.insert_temp(id, pass);
            previous
        });
        if previous_pass != Some(pass) {
            let target = previous_pass.is_some() && self.settings_open;
            let progress = ctx.animate_bool_with_time(id, target, MOTION_SETTINGS_FADE);
            self.settings_visibility = egui::emath::easing::quadratic_in_out(progress);
        }
        if self.settings_visibility != if self.settings_open { 1.0 } else { 0.0 } {
            ctx.request_repaint();
        }
    }

    pub(crate) fn settings_popup(&mut self, ctx: &egui::Context) {
        self.settings_animation(ctx);
        if !self.settings_visible() {
            return;
        }
        let frame = settings_window_frame(&ctx.style());
        let margins = frame.total_margin().sum();
        let width = (ctx.screen_rect().width() - 24.0 - margins.x).clamp(1.0, SETTINGS_MAX_WIDTH);
        let max_height =
            (ctx.screen_rect().height() - 24.0 - margins.y).clamp(1.0, SETTINGS_MAX_HEIGHT);
        let id = egui::Id::new("settings_popup");
        let inert = !self.settings_open || self.time_limit.reminder_open;
        #[cfg(windows)]
        let inert = inert || self.session_visible();
        super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: id,
                backdrop_id: egui::Id::new("settings_backdrop"),
                title: "Settings",
                level: super::super::popup::ModalLevel::Base,
                opacity: self.settings_visibility,
                frame: frame.multiply_with_opacity(self.settings_visibility),
                width,
            },
            |ui| {
                ui.multiply_opacity(self.settings_visibility);
                ui.scope_builder(
                    egui::UiBuilder {
                        disabled: inert,
                        ..Default::default()
                    },
                    |ui| self.settings_view(ui, ctx, max_height),
                );
            },
        );
    }

    pub(in crate::app::ui) fn settings_view(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        max_height: f32,
    ) {
        let close = ui
            .horizontal(|ui| {
                let width = ui.available_width();
                let close = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        settings_close_button(ui)
                    })
                    .inner;
                ui.put(
                    egui::Rect::from_center_size(
                        egui::pos2(close.rect.right() - width / 2.0, close.rect.center().y),
                        Vec2::new(
                            (width - SETTINGS_TITLE_WIDTH).max(0.0),
                            SETTINGS_HEADING_HEIGHT,
                        ),
                    ),
                    egui::Label::new(section_title("Settings")),
                );
                close.clicked()
            })
            .inner;
        if close {
            self.close_settings(ctx);
            ctx.request_repaint();
        }
        ui.add_space(SPACE_MD);
        let scroll_top = ui.cursor().top();
        let scroll_max = (max_height - (scroll_top - ui.max_rect().top())).max(1.0);
        ui.scope_builder(
            egui::UiBuilder {
                disabled: !self.settings_open,
                max_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(ui.max_rect().left(), scroll_top),
                    Vec2::new(ui.available_width(), scroll_max),
                )),
                ..Default::default()
            },
            |ui| {
                with_scroll_hover(ui, egui::Id::new("settings_content"), |ui, style| {
                    egui::ScrollArea::vertical()
                        .id_salt("settings_content")
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_style(style.clone());
                            status_alerts(ui, self);
                            let mut moved = None;
                            ui.columns(2, |columns| {
                                for (index, column) in columns.iter_mut().enumerate() {
                                    let selected = index == 0;
                                    let (title, hint) = if selected {
                                        ("Selected channels", " · click to remove")
                                    } else {
                                        ("Available channels", " · click to add")
                                    };
                                    column.horizontal(|ui| {
                                        ui.set_min_height(SETTINGS_HEADING_HEIGHT);
                                        let mut heading = egui::text::LayoutJob::default();
                                        section_group_title(title)
                                        .append_to(
                                            &mut heading,
                                            ui.style(),
                                            egui::FontSelection::Default,
                                            egui::Align::BOTTOM,
                                        );
                                        RichText::new(hint)
                                        .weak()
                                        .append_to(
                                            &mut heading,
                                            ui.style(),
                                            egui::FontSelection::Default,
                                            egui::Align::BOTTOM,
                                        );
                                        ui.add(egui::Label::new(heading).wrap());
                                    });
                                    let scroll_style = column.spacing().scroll;
                                    column.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                                    with_scroll_hover(
                                        column,
                                        egui::Id::new(("settings_channels", selected)),
                                        |ui, style| {
                                            egui::ScrollArea::vertical()
                                                .id_salt(("settings_channels", selected))
                                                .scroll_bar_visibility(
                                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                                )
                                                .max_height(SETTINGS_LIST_MAX_HEIGHT)
                                                .min_scrolled_height(SETTINGS_LIST_MIN_HEIGHT)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.set_style(style.clone());
                                                    for channel in self.workspace.subscriptions.iter().filter(
                                                        |channel| {
                                                            self.workspace.selected_channels
                                                                .contains(&channel.channel_id)
                                                                == selected
                                                        },
                                                    ) {
                                                        if settings_channel_row(
                                                            ui,
                                                            channel,
                                                            &mut self.images,
                                                            selected,
                                                        )
                                                        .clicked()
                                                        {
                                                            moved = Some((
                                                                channel.channel_id.clone(),
                                                                selected,
                                                            ));
                                                        }
                                                    }
                                                })
                                        },
                                    );
                                    column.spacing_mut().scroll = scroll_style;
                                }
                            });
                            if let Some((channel_id, selected)) = moved {
                                self.move_settings_channel(channel_id, selected);
                            }
                            ui.columns(2, |columns| {
                                let ui = &mut columns[0];
                                ui.label(section_group_title("Theme"));
                                for row in Theme::ALL.chunks(5) {
                                    ui.horizontal_wrapped(|ui| {
                                        for &theme in row {
                                            if theme_swatch(
                                                ui,
                                                theme,
                                                self.preferences.theme == theme,
                                            )
                                            .clicked()
                                            {
                                                self.set_theme(ctx, theme);
                                            }
                                        }
                                    });
                                }
                                let ui = &mut columns[1];
                                let enabled = self.preferences.discord_presence;
                                if switch_row(
                                    ui,
                                    "discord_presence_switch",
                                    enabled,
                                    "Discord Rich Presence",
                                )
                                .clicked()
                                {
                                    self.set_discord_presence(!enabled);
                                }
                                if enabled && self.presence.app_id.is_none() {
                                    ui.label(
                                        RichText::new(
                                            "Add discord_app_id.json beside the app to enable Discord Rich Presence.",
                                        )
                                            .weak(),
                                    );
                                }
                                ui.add_space(SPACE_MD);
                                let enabled = self.preferences.time_limit_minutes.is_some();
                                if switch_row(ui, "time_limit_switch", enabled, "Time limit").clicked()
                                {
                                    self.set_time_limit(if enabled {
                                        None
                                    } else {
                                        Some(DEFAULT_TIME_LIMIT_MINUTES)
                                    });
                                }
                                if let Some(limit) = self.preferences.time_limit_minutes {
                                    let mut minutes = limit;
                                    ui.horizontal(|ui| {
                                        ui.label("Remind after");
                                        let changed = ui
                                            .add_sized(
                                                Vec2::new(TIME_LIMIT_FIELD_WIDTH, SWITCH_HEIGHT),
                                                egui::DragValue::new(&mut minutes)
                                                    .range(
                                                        MIN_TIME_LIMIT_MINUTES
                                                            ..=MAX_TIME_LIMIT_MINUTES,
                                                    )
                                                    .speed(1.0),
                                            )
                                            .changed();
                                        ui.label("min");
                                        if changed {
                                            self.set_time_limit(Some(minutes));
                                        }
                                    });
                                }
                            });
                            ui.add_space(SPACE_MD);
                            self.cookie_settings(ui);
                        })
                });
            },
        );
    }
}
