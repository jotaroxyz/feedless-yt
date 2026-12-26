use super::layout::centered;
use super::motion::{hover_amount, hover_visuals};
use crate::app::format::initials;
use crate::app::FeedlessApp;
use crate::design::tokens::{FONT_SMALL, FONT_TITLE, RADIUS_MD, SPACE_MD, SPACE_XL, SPACE_XS};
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
        ui.add_space(SPACE_XL);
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

pub(in crate::app::ui) fn history_heading_row(
    ui: &mut egui::Ui,
    heading: std::sync::Arc<egui::Galley>,
) -> bool {
    let heading_size = heading.size();
    let (_, row) = ui.allocate_space(Vec2::new(ui.available_width(), heading_size.y));
    if ui.is_rect_visible(row) {
        ui.painter()
            .galley(row.min, heading, ui.visuals().text_color());
    }
    let text_color = ui.visuals().widgets.inactive.text_color();
    let button_text = ui.painter().layout_no_wrap(
        "Clear history".into(),
        egui::FontId::proportional(FONT_SMALL),
        text_color,
    );
    let button_size = Vec2::new(
        button_text.size().x + 2.0 * SPACE_MD,
        button_text.size().y + 2.0 * SPACE_XS,
    );
    let button_rect = egui::Rect::from_min_size(
        egui::pos2(
            row.right() - button_size.x,
            row.center().y - button_size.y / 2.0,
        ),
        button_size,
    );
    let response = ui.interact(
        button_rect,
        egui::Id::new("clear_watch_history"),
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
            "Clear watch history",
        )
    });
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(button_rect) {
        let widgets = &ui.visuals().widgets;
        let amount = hover_amount(ui, response.id, response.hovered());
        let (fill, stroke) = if response.has_focus() {
            (
                widgets.hovered.weak_bg_fill,
                Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
            )
        } else if response.is_pointer_button_down_on() {
            (widgets.active.weak_bg_fill, Stroke::NONE)
        } else {
            (
                egui::Color32::TRANSPARENT.lerp_to_gamma(widgets.hovered.weak_bg_fill, amount),
                Stroke::NONE,
            )
        };
        if fill != egui::Color32::TRANSPARENT || stroke != Stroke::NONE {
            ui.painter()
                .rect(button_rect, widgets.hovered.rounding, fill, stroke);
        }
        ui.painter().galley(
            button_rect.center() - button_text.size() / 2.0,
            button_text,
            text_color,
        );
    }
    response.clicked()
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
