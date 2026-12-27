use super::super::updater::UpdatePhase;
use super::super::FeedlessApp;
use super::settings::settings_window_frame;
use super::widgets::{animated_button, section_title};
use crate::design::tokens::{SPACE_SM, SPACE_XS};
use eframe::egui;

enum UpdateAction {
    Download,
    Cancel,
    Later,
}

fn prompt(
    ui: &mut egui::Ui,
    title: &str,
    body: impl Into<egui::WidgetText>,
    accept: &str,
    action: &mut Option<UpdateAction>,
) {
    ui.label(section_title(title));
    ui.add_space(SPACE_XS);
    ui.add(egui::Label::new(body).wrap());
    ui.add_space(SPACE_SM);
    ui.horizontal(|ui| {
        if animated_button(ui, egui::Button::new(accept)).clicked() {
            *action = Some(UpdateAction::Download);
        }
        if animated_button(ui, egui::Button::new("Later")).clicked() {
            *action = Some(UpdateAction::Later);
        }
    });
}

impl FeedlessApp {
    pub(crate) fn update_popup(&mut self, ctx: &egui::Context) {
        if !self.update_prompt_visible() {
            return;
        }
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).clamp(1.0, 440.0);
        let frame = settings_window_frame(&ctx.style());
        let mut action = None;
        super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: egui::Id::new("update_popup"),
                backdrop_id: egui::Id::new("update_backdrop"),
                title: "Update",
                level: super::super::popup::ModalLevel::Base,
                opacity: 1.0,
                frame,
                width,
            },
            |ui| match &self.updater {
                UpdatePhase::Prompt(release) => prompt(
                    ui,
                    "Update available",
                    format!("Feedless {} is available.", release.version),
                    "Update",
                    &mut action,
                ),
                UpdatePhase::Downloading { release, .. } => {
                    ui.label(section_title("Updating Feedless"));
                    ui.add_space(SPACE_XS);
                    ui.add(
                        egui::Label::new(format!(
                            "Downloading and verifying Feedless {}…",
                            release.version
                        ))
                        .wrap(),
                    );
                    ui.add_space(SPACE_SM);
                    ui.horizontal(|ui| {
                        if animated_button(ui, egui::Button::new("Cancel")).clicked() {
                            action = Some(UpdateAction::Cancel);
                        }
                    });
                }
                UpdatePhase::Failed { message, .. } => {
                    let color = ui.visuals().error_fg_color;
                    prompt(
                        ui,
                        "Update failed",
                        egui::RichText::new(message).color(color),
                        "Retry",
                        &mut action,
                    );
                }
                _ => {}
            },
        );
        if let Some(action) = action {
            match action {
                UpdateAction::Download => self.download_update(ctx),
                UpdateAction::Cancel => self.cancel_update_download(),
                UpdateAction::Later => self.dismiss_update(),
            }
            ctx.request_repaint();
        }
    }
}
