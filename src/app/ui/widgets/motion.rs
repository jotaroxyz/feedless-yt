use eframe::egui::{self, Stroke};

pub(in crate::app::ui) fn hover_amount(ui: &egui::Ui, id: egui::Id, hovered: bool) -> f32 {
    if !ui.is_enabled() {
        return 0.0;
    }
    let progress =
        ui.ctx()
            .animate_bool_with_time(id.with("hover"), hovered, ui.style().animation_time);
    egui::emath::easing::quadratic_in_out(progress)
}

pub(in crate::app::ui) fn mix_stroke(from: Stroke, to: Stroke, amount: f32) -> Stroke {
    Stroke::new(
        egui::lerp(from.width..=to.width, amount),
        from.color.lerp_to_gamma(to.color, amount),
    )
}

pub(in crate::app::ui) fn mix_hover(
    widgets: &egui::style::Widgets,
    amount: f32,
) -> egui::style::WidgetVisuals {
    let from = widgets.inactive;
    let to = widgets.hovered;
    egui::style::WidgetVisuals {
        bg_fill: from.bg_fill.lerp_to_gamma(to.bg_fill, amount),
        weak_bg_fill: from.weak_bg_fill.lerp_to_gamma(to.weak_bg_fill, amount),
        bg_stroke: mix_stroke(from.bg_stroke, to.bg_stroke, amount),
        fg_stroke: mix_stroke(from.fg_stroke, to.fg_stroke, amount),
        rounding: from.rounding * (1.0 - amount) + to.rounding * amount,
        expansion: egui::lerp(from.expansion..=to.expansion, amount),
    }
}

pub(in crate::app::ui) fn hover_visuals(
    ui: &egui::Ui,
    response: &egui::Response,
) -> egui::style::WidgetVisuals {
    let amount = hover_amount(ui, response.id, response.hovered());
    if !ui.is_enabled()
        || response.has_focus()
        || response.is_pointer_button_down_on()
        || response.clicked()
    {
        *ui.style().interact(response)
    } else {
        mix_hover(&ui.visuals().widgets, amount)
    }
}

pub(in crate::app::ui) fn with_scroll_hover<R>(
    ui: &mut egui::Ui,
    salt: egui::Id,
    show: impl FnOnce(&mut egui::Ui, &std::sync::Arc<egui::Style>) -> R,
) -> R {
    let style = ui.style().clone();
    let id = ui.make_persistent_id(salt).with(1);
    let previous = ui.ctx().read_response(id);
    if let Some(response) = &previous {
        if ui.is_rect_visible(response.rect) && ui.is_enabled() && response.enabled() {
            let amount = hover_amount(ui, id, response.hovered());
            let visuals = mix_hover(&style.visuals.widgets, amount);
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive = visuals;
            widgets.hovered = visuals;
            if style.spacing.scroll.floating {
                let opacity_amount = if response.is_pointer_button_down_on() || response.dragged() {
                    1.0
                } else {
                    amount
                };
                let outer = response
                    .rect
                    .with_min_x(ui.available_rect_before_wrap().left());
                let outer_amount =
                    hover_amount(ui, id.with("outer"), ui.rect_contains_pointer(outer));
                let scroll = &mut ui.spacing_mut().scroll;
                let handle = egui::lerp(
                    scroll.dormant_handle_opacity..=scroll.active_handle_opacity,
                    outer_amount,
                );
                let handle = egui::lerp(handle..=scroll.interact_handle_opacity, opacity_amount);
                let background = egui::lerp(
                    scroll.dormant_background_opacity..=scroll.active_background_opacity,
                    outer_amount,
                );
                let background = egui::lerp(
                    background..=scroll.interact_background_opacity,
                    opacity_amount,
                );
                scroll.dormant_handle_opacity = handle;
                scroll.active_handle_opacity = handle;
                scroll.interact_handle_opacity = handle;
                scroll.dormant_background_opacity = background;
                scroll.active_background_opacity = background;
                scroll.interact_background_opacity = background;
            }
        }
    }
    let result = show(ui, &style);
    ui.set_style(style);
    if previous.is_none() {
        if let Some(response) = ui.ctx().read_response(id) {
            if ui.is_rect_visible(response.rect) {
                hover_amount(ui, id, false);
                hover_amount(ui, id.with("outer"), false);
            }
        }
    }
    result
}
