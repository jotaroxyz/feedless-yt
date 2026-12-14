use crate::design::tokens::CONTENT_WIDTH_SHARE;
use eframe::egui::{self, Vec2};

pub(in crate::app::ui) fn centered(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(|ui| {
        content(ui);
    });
}

pub(in crate::app::ui) fn content_rect(available: egui::Rect, ctx: &egui::Context) -> egui::Rect {
    let width = ctx
        .input(|input| input.viewport().monitor_size)
        .map_or(available.width(), |monitor| monitor.x * CONTENT_WIDTH_SHARE)
        .min(available.width());
    egui::Rect::from_center_size(available.center(), Vec2::new(width, available.height()))
}
