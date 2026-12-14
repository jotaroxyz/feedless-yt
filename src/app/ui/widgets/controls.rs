use super::layout::centered;
use super::motion::{hover_amount, hover_visuals};
use crate::app::format::initials;
use crate::app::FeedlessApp;
use crate::design::tokens::{FONT_TITLE, RADIUS_MD, SPACE_XS};
use eframe::egui::{self, RichText, Stroke, Vec2};

pub(in crate::app::ui) fn animated_button(
    ui: &mut egui::Ui,
    button: egui::Button<'_>,
) -> egui::Response {
    let widgets = ui.visuals().widgets.clone();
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

pub(in crate::app::ui) fn alert(ui: &mut egui::Ui, message: &str, error: bool) {
    let color = if error {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().hyperlink_color
    };
    ui.colored_label(color, message);
    ui.add_space(SPACE_XS);
}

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
