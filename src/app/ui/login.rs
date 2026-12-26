use super::super::FeedlessApp;
use super::widgets::{brand, centered, primary_button, secondary_button};
use crate::design::tokens::FONT_DISPLAY;
use eframe::egui::RichText;

impl FeedlessApp {
    pub(in crate::app::ui) fn login_view(&mut self, ui: &mut egui::Ui) {
        centered(ui, |ui| {
            ui.add_space(80.0);
            brand(ui);
            ui.add_space(20.0);
            ui.label(
                RichText::new("Your feed, intentionally smaller")
                    .size(FONT_DISPLAY)
                    .strong(),
            );
            ui.label("Sign in to choose which subscribed channels appear here.");
            ui.add_space(22.0);
            if self.busy() {
                ui.spinner();
                ui.label("Waiting for Google sign-in…");
                if let Some(url) = self.work.login_url.clone() {
                    ui.add_space(10.0);
                    if secondary_button(ui, "Copy Google sign-in link") {
                        ui.ctx().copy_text(url);
                    }
                }
            } else if ui
                .add_enabled_ui(self.workspace.client.is_some(), |ui| {
                    primary_button(ui, "Log in with Google")
                })
                .inner
            {
                self.login(ui.ctx());
            }
            ui.add_space(10.0);
            if self.cleanup_pending
                && !self.busy()
                && secondary_button(ui, "Retry clearing saved data")
            {
                self.cleanup_pending = false;
                self.start_logout(ui.ctx(), None);
            }
        });
    }
}
