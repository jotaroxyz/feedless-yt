// settings popup: channel selection, theme, presence, and the section
// headers around the cookie controls owned by `cookies`.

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
    SPACE_MD,
};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

pub(in crate::app::ui) fn settings_window_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::window(style).inner_margin(style.spacing.window_margin * 3.0)
}

pub(in crate::app::ui) fn settings_channel_row(
    ui: &mut egui::Ui,
    channel: &Subscription,
    images: &mut images::ImageCache,
    selected: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 48.0));
    let response = ui
        .interact(
            rect,
            egui::Id::new(("settings_channel", &channel.channel_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    super::tests::record_channel(&channel.channel_id, &response, ui.clip_rect());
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
            Vec2::splat(32.0),
        );
        let texture = channel
            .thumbnail_url
            .as_deref()
            .and_then(|url| images.get(ui.ctx(), url));
        avatar(ui, avatar_rect, texture.as_ref(), &channel.title, 13.0);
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
    let (_, rect) = ui.allocate_space(Vec2::splat(44.0));
    let response = ui
        .interact(rect, egui::Id::new(("theme", theme)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    super::tests::record_theme(theme, &response, ui.clip_rect());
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
    ui.painter().circle_filled(center, 16.0, palette.background);
    let half = (0..=24)
        .map(|step| center + Vec2::angled(step as f32 * std::f32::consts::PI / 24.0) * 16.0)
        .collect();
    ui.painter().add(egui::Shape::convex_polygon(
        half,
        palette.accent,
        Stroke::NONE,
    ));
    ui.painter().circle_stroke(
        center,
        16.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    if selected || amount > 0.0 || response.is_pointer_button_down_on() {
        ui.painter().circle_stroke(
            center,
            19.0,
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
            21.0,
            Stroke::new(1.0_f32, ui.visuals().text_color()),
        );
        response.show_tooltip_text(description);
        response
    } else {
        response.on_hover_text(description)
    }
}

pub(in crate::app::ui) fn presence_switch(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(44.0, 24.0));
    let id = egui::Id::new("discord_presence_switch");
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    super::tests::record_discord_toggle(&response, ui.clip_rect());
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            enabled,
            "Discord Rich Presence",
        )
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
    ui.painter().rect(rect, 12.0, fill, visuals.bg_stroke);
    let progress = ui
        .ctx()
        .animate_bool_with_time(id.with("knob"), enabled, MOTION_HOVER);
    let eased = egui::emath::easing::quadratic_in_out(progress);
    let knob_x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), eased);
    ui.painter()
        .circle_filled(egui::pos2(knob_x, rect.center().y), 9.0, Color32::WHITE);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            14.0,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
    response.on_hover_text("Discord Rich Presence")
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
            // seed closed before the first opening; update and popup share one animation tick.
            let target = previous_pass.is_some() && self.settings_open;
            let progress = ctx.animate_bool_with_time(id, target, MOTION_SETTINGS_FADE);
            self.settings_visibility = egui::emath::easing::quadratic_in_out(progress);
        }
        if self.settings_visibility != if self.settings_open { 1.0 } else { 0.0 } {
            ctx.request_repaint();
        }
    }

    pub(crate) fn settings_popup(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        super::tests::reset_settings_records();
        self.settings_animation(ctx);
        if !self.settings_visible() {
            return;
        }
        let screen = ctx.screen_rect();
        let frame = settings_window_frame(&ctx.style());
        let size = (screen.size() - Vec2::splat(24.0) - frame.total_margin().sum())
            .min(Vec2::new(SETTINGS_MAX_WIDTH, SETTINGS_MAX_HEIGHT))
            .max(Vec2::splat(1.0));
        let id = egui::Id::new("settings_popup");
        let measured_size = egui::containers::AreaState::load(ctx, id)
            .map(|state| state.rect().size())
            .unwrap_or(size + frame.total_margin().sum());
        // a raised cookie popup dims this window, so its controls go inert
        // beneath it even while settings itself is open.
        #[cfg(windows)]
        let inert = !self.settings_open || self.cookie_popup_open();
        #[cfg(not(windows))]
        let inert = !self.settings_open;
        let popup = super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: id,
                backdrop_id: egui::Id::new("settings_backdrop"),
                title: "Settings",
                level: super::super::popup::ModalLevel::Base,
                opacity: self.settings_visibility,
                frame: frame.multiply_with_opacity(self.settings_visibility),
                sizing: super::super::popup::ModalSizing::Fixed {
                    pos: screen.center() - measured_size * 0.5,
                    size,
                },
            },
            |ui| {
                ui.multiply_opacity(self.settings_visibility);
                // UiBuilder disables interaction without adding egui's disabled-color tint.
                ui.scope_builder(
                    egui::UiBuilder {
                        disabled: inert,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_min_width(size.x);
                        self.settings_view(ui, ctx);
                    },
                );
            },
        );
        if popup.is_some_and(|popup| (popup.response.rect.size() - measured_size).length() > 0.1) {
            ctx.request_discard("center settings using its measured content height");
        }
    }

    pub(in crate::app::ui) fn settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                        Vec2::new((width - 64.0).max(0.0), 32.0),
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
        ui.scope_builder(
            egui::UiBuilder {
                disabled: !self.settings_open,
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
                                    column.horizontal(|ui| {
                                        ui.set_min_height(32.0);
                                        let mut heading = egui::text::LayoutJob::default();
                                        section_group_title(if selected {
                                            "Selected channels"
                                        } else {
                                            "Available channels"
                                        })
                                        .append_to(
                                            &mut heading,
                                            ui.style(),
                                            egui::FontSelection::Default,
                                            egui::Align::BOTTOM,
                                        );
                                        RichText::new(if selected {
                                            " · click to remove"
                                        } else {
                                            " · click to add"
                                        })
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
                                    let scroll = with_scroll_hover(
                                        column,
                                        egui::Id::new(("settings_channels", selected)),
                                        |ui, style| {
                                            egui::ScrollArea::vertical()
                                                .id_salt(("settings_channels", selected))
                                                .scroll_bar_visibility(
                                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                                )
                                                .max_height(240.0)
                                                .min_scrolled_height(48.0)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.set_style(style.clone());
                                                    for channel in self.subscriptions.iter().filter(
                                                        |channel| {
                                                            self.selected_channels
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
                                    #[cfg(test)]
                                    super::tests::record_settings_scroll(selected, &scroll, column);
                                    #[cfg(not(test))]
                                    let _ = scroll;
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
                                ui.label(section_group_title("Discord Rich Presence"));
                                let enabled = self.preferences.discord_presence;
                                if presence_switch(ui, enabled).clicked() {
                                    self.set_discord_presence(!enabled);
                                }
                                if enabled && self.presence_app_id.is_none() {
                                    ui.label(
                                        RichText::new(
                                            "Set FEEDLESS_DISCORD_APP_ID in .env or add discord_app_id.json beside the app",
                                        )
                                            .weak(),
                                    );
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
