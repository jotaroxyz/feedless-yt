use crate::design::tokens::{FONT_HEADING, FONT_SECTION};
use eframe::egui::{self, RichText};

pub(in crate::app::ui) fn brand(ui: &mut egui::Ui) {
    ui.label(
        RichText::new("FEEDLESS")
            .size(16.0)
            .color(ui.visuals().hyperlink_color)
            .strong(),
    );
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

pub(in crate::app::ui) fn card_text_job(
    text: &str,
    width: f32,
    rows: usize,
    size: f32,
    color: egui::Color32,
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
