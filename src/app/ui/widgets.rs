use super::super::format::initials;
use super::super::FeedlessApp;
use crate::design::tokens::{FONT_HEADING, FONT_SECTION, FONT_TITLE, RADIUS_MD, SPACE_XS};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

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

pub(in crate::app::ui) fn animated_button(
    ui: &mut egui::Ui,
    button: egui::Button<'_>,
) -> egui::Response {
    let widgets = ui.visuals().widgets.clone();
    // interaction is resolved before the pass from the previous widget rectangle.
    let previous = ui.ctx().read_response(ui.next_auto_id());
    if let Some(response) = &previous {
        if ui.is_rect_visible(response.rect) && ui.is_enabled() && response.enabled() {
            let visuals = hover_visuals(ui, response);
            let style = &mut ui.visuals_mut().widgets;
            style.inactive = visuals;
            style.hovered = visuals;
        }
    }
    let response = ui.add(button);
    if previous.is_none() && ui.is_rect_visible(response.rect) {
        hover_amount(ui, response.id, false);
    }
    ui.visuals_mut().widgets = widgets;
    if response.enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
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

pub(in crate::app::ui) fn centered(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(|ui| {
        content(ui);
    });
}

pub(in crate::app::ui) fn brand(ui: &mut egui::Ui) {
    ui.label(
        RichText::new("FEEDLESS")
            .size(16.0)
            .color(ui.visuals().hyperlink_color)
            .strong(),
    );
}

pub(in crate::app::ui) fn alert(ui: &mut egui::Ui, message: &str, error: bool) {
    let color = if error {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().hyperlink_color
    };
    ui.colored_label(color, message);
    ui.add_space(SPACE_XS);
}

/// the page's error, preference-error, and notice alerts, in that order.
pub(in crate::app::ui) fn status_alerts(ui: &mut egui::Ui, app: &FeedlessApp) {
    for (message, error) in [
        (app.error.as_deref(), true),
        (app.preference_error.as_deref(), true),
        (app.notice.as_deref(), false),
    ] {
        if let Some(message) = message {
            alert(ui, message, error);
        }
    }
}

pub(in crate::app::ui) fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    centered(ui, |ui| {
        ui.add_space(100.0);
        ui.label(RichText::new(title).size(FONT_TITLE).strong());
        ui.label(RichText::new(body).weak());
    });
}

pub(in crate::app::ui) fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    let fill = ui.visuals().selection.bg_fill;
    let text = RichText::new(label)
        .strong()
        .color(ui.visuals().selection.stroke.color);
    let response = ui.add_sized([220.0, 40.0], |ui: &mut egui::Ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = fill.lerp_to_gamma(widgets.hovered.fg_stroke.color, 0.12);
        widgets.active.weak_bg_fill = fill;
        animated_button(ui, egui::Button::new(text))
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.clicked()
}

pub(in crate::app::ui) fn secondary_button(ui: &mut egui::Ui, label: &str) -> bool {
    animated_button(ui, egui::Button::new(label)).clicked()
}

pub(in crate::app::ui) fn content_rect(available: egui::Rect, ctx: &egui::Context) -> egui::Rect {
    let width = ctx
        .input(|input| input.viewport().monitor_size)
        .map_or(available.width(), |monitor| monitor.x * 0.8)
        .min(available.width());
    egui::Rect::from_center_size(available.center(), Vec2::new(width, available.height()))
}

pub(in crate::app::ui) fn card_text_job(
    text: &str,
    width: f32,
    rows: usize,
    size: f32,
    color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size),
        color,
        width,
    );
    job.wrap.max_rows = rows;
    job.wrap.overflow_character = Some('…');
    job
}

pub(in crate::app::ui) fn show_all_history_button(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    remaining: usize,
) -> bool {
    let (_, rect) = ui.allocate_space(Vec2::new(width, height));
    let response = ui.interact(
        rect,
        egui::Id::new("show_all_history"),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            "Show all watch history",
        )
    });
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    painter.rect_filled(rect, RADIUS_MD, ui.visuals().faint_bg_color);
    if response.hovered() || response.has_focus() {
        painter.rect_stroke(
            rect,
            RADIUS_MD,
            Stroke::new(2.0_f32, ui.visuals().hyperlink_color),
        );
    }
    painter.text(
        rect.center() + Vec2::new(0.0, -10.0),
        egui::Align2::CENTER_CENTER,
        format!("+{remaining}"),
        egui::FontId::proportional(20.0),
        ui.visuals().text_color(),
    );
    painter.text(
        rect.center() + Vec2::new(0.0, 14.0),
        egui::Align2::CENTER_CENTER,
        "Show all",
        egui::FontId::proportional(13.0),
        ui.visuals().weak_text_color(),
    );
    response.clicked()
}

pub(in crate::app::ui) fn section_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("Signika".into()))
}

pub(in crate::app::ui) fn section_title(text: &str) -> RichText {
    RichText::new(text)
        .font(section_font(FONT_HEADING))
        .strong()
}

pub(in crate::app::ui) fn section_group_title(text: &str) -> RichText {
    RichText::new(text)
        .font(section_font(FONT_SECTION))
        .strong()
}

/// circular avatar filling `rect`: the photo when loaded, otherwise initials
/// on the selection fill.
pub(in crate::app::ui) fn avatar(
    ui: &egui::Ui,
    rect: egui::Rect,
    texture: Option<&egui::TextureHandle>,
    name: &str,
    initials_size: f32,
) {
    let radius = rect.width() / 2.0;
    if let Some(texture) = texture {
        egui::Image::new(texture)
            .rounding(radius)
            .paint_at(ui, rect);
        return;
    }
    let painter = ui.painter();
    painter.circle_filled(rect.center(), radius, ui.visuals().selection.bg_fill);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initials(name),
        egui::FontId::proportional(initials_size),
        ui.visuals().selection.stroke.color,
    );
}
