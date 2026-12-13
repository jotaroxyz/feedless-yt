// hand-painted icon controls and the glyph helpers they share.

#[cfg(windows)]
use super::super::CookieStatus;
use super::widgets::hover_amount;
use crate::design::tokens::RADIUS_SM;
use eframe::egui::{self, Color32, Stroke, Vec2};

/// angle the checking indicators rotate with.
#[cfg(windows)]
fn rotating_angle(ui: &egui::Ui) -> f32 {
    (ui.ctx().input(|input| input.time) * 3.0 % (2.0 * std::f64::consts::PI)) as f32
}

/// line-stepped arc from `start` over `sweep` radians; returns its end angle.
#[cfg(windows)]
fn arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start: f32,
    sweep: f32,
    segments: usize,
    stroke: Stroke,
) -> f32 {
    let points: Vec<egui::Pos2> = (0..=segments)
        .map(|step| center + Vec2::angled(start + step as f32 / segments as f32 * sweep) * radius)
        .collect();
    painter.add(egui::Shape::line(points, stroke));
    start + sweep
}

/// arrowhead closing the refresh arc at `end_angle`.
#[cfg(windows)]
fn arc_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let end = center + Vec2::angled(end_angle) * radius;
    let tangent = Vec2::angled(end_angle + std::f32::consts::FRAC_PI_2);
    let radial = Vec2::angled(end_angle);
    let base = end - tangent * 4.5;
    for wing in [base + radial * 2.8, base - radial * 2.8] {
        painter.line_segment([end, wing], stroke);
    }
}

/// crossing lines of half-length `extent` (the close X, the disconnected ×).
fn cross(painter: &egui::Painter, center: egui::Pos2, extent: f32, stroke: Stroke) {
    for sign in [1.0_f32, -1.0] {
        painter.line_segment(
            [
                center + Vec2::new(-extent, -extent * sign),
                center + Vec2::new(extent, extent * sign),
            ],
            stroke,
        );
    }
}

/// gear for the settings row of the profile menu.
pub(in crate::app::ui) fn gear_glyph(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    painter.circle_stroke(center, 5.0, stroke);
    painter.circle_stroke(center, 2.0, stroke);
    for tooth in 0..8 {
        let direction = Vec2::angled(tooth as f32 * std::f32::consts::TAU / 8.0);
        painter.line_segment([center + direction * 5.0, center + direction * 8.0], stroke);
    }
}

/// door-and-arrow for the log-out row of the profile menu.
pub(in crate::app::ui) fn logout_glyph(
    painter: &egui::Painter,
    center: egui::Pos2,
    color: Color32,
) {
    let stroke = Stroke::new(1.5_f32, color);
    painter.add(egui::Shape::line(
        vec![
            center + Vec2::new(0.0, -7.0),
            center + Vec2::new(-7.0, -7.0),
            center + Vec2::new(-7.0, 7.0),
            center + Vec2::new(0.0, 7.0),
        ],
        stroke,
    ));
    painter.line_segment(
        [center + Vec2::new(-3.0, 0.0), center + Vec2::new(8.0, 0.0)],
        stroke,
    );
    painter.add(egui::Shape::line(
        vec![
            center + Vec2::new(4.0, -4.0),
            center + Vec2::new(8.0, 0.0),
            center + Vec2::new(4.0, 4.0),
        ],
        stroke,
    ));
}

/// idle-transparent icon chrome: hover fill, focus ring.
fn icon_chrome(ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, amount: f32) {
    if amount > 0.0 {
        let visuals = if response.is_pointer_button_down_on() {
            &ui.visuals().widgets.active
        } else {
            &ui.visuals().widgets.hovered
        };
        ui.painter().rect(
            rect,
            RADIUS_SM,
            visuals.weak_bg_fill.gamma_multiply(amount),
            Stroke::new(
                1.0_f32,
                ui.visuals().text_color().gamma_multiply(0.15 * amount),
            ),
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            RADIUS_SM,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
}

#[cfg(windows)]
pub(in crate::app::ui) fn cookie_refresh_button(
    ui: &mut egui::Ui,
    checking: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::splat(24.0));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id("cookie_refresh"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    super::tests::record_cookie_refresh(&response, ui.clip_rect());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            "Refresh connection status",
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) {
        return response.on_hover_text("Refresh connection status");
    }
    icon_chrome(
        ui,
        rect,
        &response,
        hover_amount(ui, response.id, response.hovered()),
    );
    let center = rect.center();
    let stroke = Stroke::new(1.5_f32, ui.visuals().text_color());
    let start = if checking {
        rotating_angle(ui)
    } else {
        -std::f32::consts::FRAC_PI_2
    };
    let end = arc(ui.painter(), center, 6.5, start, 4.4, 14, stroke);
    if checking {
        ui.painter()
            .circle_filled(center, 1.8, ui.visuals().weak_text_color());
    } else {
        arc_arrow(ui.painter(), center, 6.5, end, stroke);
    }
    response.on_hover_text("Refresh connection status")
}

pub(in crate::app::ui) fn settings_close_button(ui: &mut egui::Ui) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::splat(32.0));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id("settings_close"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    super::tests::record_close(&response, ui.clip_rect());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Close settings")
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let amount = hover_amount(ui, response.id, response.hovered());
    let amount = if response.is_pointer_button_down_on() {
        1.0
    } else {
        amount
    };
    icon_chrome(ui, rect, &response, amount);
    cross(
        ui.painter(),
        rect.center(),
        6.0,
        Stroke::new(1.5_f32, ui.visuals().text_color()),
    );
    response.on_hover_text("Close settings")
}

#[cfg(windows)]
pub(in crate::app::ui) fn cookie_status_indicator(
    ui: &mut egui::Ui,
    status: CookieStatus,
    detail: Option<&str>,
) {
    let (label, color) = match status {
        CookieStatus::Connected => ("Connected", Color32::from_rgb(46, 158, 98)),
        CookieStatus::SavedSession => (
            "Connection via saved session",
            Color32::from_rgb(46, 158, 98),
        ),
        CookieStatus::NotConnected => ("Not connected", ui.visuals().error_fg_color),
        CookieStatus::Checking => ("Checking…", ui.visuals().weak_text_color()),
        CookieStatus::Unknown => ("Not checked yet", ui.visuals().weak_text_color()),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
        let center = rect.center();
        let painter = ui.painter();
        match status {
            CookieStatus::Connected | CookieStatus::SavedSession => {
                painter.circle_filled(center, 7.0, color);
                painter.add(egui::Shape::line(
                    vec![
                        center + Vec2::new(-3.5, 0.5),
                        center + Vec2::new(-1.0, 3.0),
                        center + Vec2::new(4.0, -3.0),
                    ],
                    Stroke::new(1.8_f32, Color32::WHITE),
                ));
            }
            CookieStatus::NotConnected => {
                let stroke = Stroke::new(1.5_f32, color);
                painter.circle_stroke(center, 7.0, stroke);
                cross(painter, center, 3.0, stroke);
            }
            CookieStatus::Checking => {
                let stroke = Stroke::new(1.8_f32, color);
                arc(painter, center, 6.0, rotating_angle(ui), 4.2, 12, stroke);
                painter.circle_filled(center, 1.8, color);
            }
            CookieStatus::Unknown => {
                painter.circle_stroke(center, 7.0, Stroke::new(1.5_f32, color));
                painter.circle_filled(center, 2.0, color);
            }
        }
        ui.colored_label(color, label);
    });
    if status == CookieStatus::NotConnected {
        if let Some(detail) = detail {
            ui.add(egui::Label::new(detail).wrap());
        }
    }
}
