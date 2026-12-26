use super::super::FeedlessApp;
use super::settings::settings_window_frame;
use super::widgets::{animated_button, section_title};
use crate::design::tokens::{SPACE_SM, SPACE_XS};
use eframe::egui;

impl FeedlessApp {
    pub(crate) fn time_limit_popup(&mut self, ctx: &egui::Context) {
        if !self.time_limit.reminder_open {
            return;
        }
        #[cfg(windows)]
        if self.session_visible() {
            return;
        }
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).clamp(1.0, 440.0);
        let level = super::super::popup::ModalLevel::over(self.settings_visible());
        let frame = settings_window_frame(&ctx.style());
        let mut close_app = false;
        let mut dismiss = false;
        super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: egui::Id::new("time_limit_popup"),
                backdrop_id: egui::Id::new("time_limit_backdrop"),
                title: "Time's up",
                level,
                opacity: 1.0,
                frame,
                width,
            },
            |ui| {
                ui.label(section_title("Time's up"));
                ui.add_space(SPACE_XS);
                ui.add(
                    egui::Label::new("You've reached your time limit. Turn off the app.").wrap(),
                );
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    if animated_button(ui, egui::Button::new("Close app")).clicked() {
                        close_app = true;
                    }
                    if animated_button(ui, egui::Button::new("Dismiss")).clicked() {
                        dismiss = true;
                    }
                });
            },
        );
        if close_app {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if dismiss {
            self.dismiss_time_limit();
        }
    }
}
