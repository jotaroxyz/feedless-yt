// YouTube cookie section of the settings popup and, on Windows, the modal
// connect-your-browser popup.

#[cfg(windows)]
use super::super::CookieStatus;
use super::super::FeedlessApp;
#[cfg(windows)]
use super::icons::{cookie_refresh_button, cookie_status_indicator};
#[cfg(windows)]
use super::settings::settings_window_frame;
use super::widgets::section_group_title;
#[cfg(windows)]
use super::widgets::{animated_button, section_title, status_alerts};
#[cfg(not(windows))]
use crate::data::preferences::CookieSource;
#[cfg(windows)]
use crate::design::tokens::{SPACE_MD, SPACE_SM, SPACE_XS};
use eframe::egui;

#[cfg(not(windows))]
pub(in crate::app::ui) fn cookie_label(source: &CookieSource) -> &'static str {
    match source {
        CookieSource::DefaultBrowser => "Default browser",
        CookieSource::ConnectedBrowser => "Connected browser",
        CookieSource::Chrome => "Chrome",
        CookieSource::Edge => "Edge",
        CookieSource::Firefox => "Firefox",
        CookieSource::Brave => "Brave",
        CookieSource::File(_) => "Cookies file",
        CookieSource::None => "No cookies (public videos)",
    }
}

impl FeedlessApp {
    /// first-run modal: no close affordance, Continue only once a live probe
    /// returned signed-in cookies or a valid saved session exists.
    #[cfg(windows)]
    pub(crate) fn cookie_setup_popup(&mut self, ctx: &egui::Context) {
        if !self.cookie_popup_open() {
            return;
        }
        if self.cookie_status == CookieStatus::Unknown {
            self.start_cookie_check(ctx);
        }
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).clamp(1.0, 560.0);
        let frame = settings_window_frame(&ctx.style());
        // raised over Settings when opened from it, so the settings window
        // is dimmed along with the page behind both.
        super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: egui::Id::new("cookie_setup_popup"),
                backdrop_id: egui::Id::new("cookie_setup_backdrop"),
                title: "Connect your browser",
                level: super::super::popup::ModalLevel::over(self.settings_visible()),
                opacity: 1.0,
                frame,
                sizing: super::super::popup::ModalSizing::Centered { width },
            },
            |ui| {
                status_alerts(ui, self);
                ui.label(section_title("Connect your browser"));
                ui.add_space(SPACE_SM);
                ui.add(
                    egui::Label::new(
                        "Feedless plays videos with the YouTube session signed in to your browser. Connect that browser once; Feedless only reads its YouTube cookies when you play a video and never asks for your password.",
                    )
                    .wrap(),
                );
                ui.add_space(SPACE_SM);
                for step in [
                    "1. Click Connect browser below. Feedless registers its connector and opens the extension folder and your browser's extensions page.",
                    "2. In that browser, enable Developer mode, click Load unpacked, and select the opened extension folder.",
                    "3. Sign in to YouTube in that browser profile, if you aren't signed in already.",
                    "4. Click Check connection. When it reports Connected, you can continue.",
                ] {
                    ui.add(egui::Label::new(step).wrap());
                    ui.add_space(SPACE_XS);
                }
                ui.add_space(SPACE_XS);
                cookie_status_indicator(ui, self.cookie_status, self.cookie_check_error.as_deref());
                ui.add_space(SPACE_MD);
                let mut complete = false;
                let mut close = false;
                ui.horizontal(|ui| {
                    let connecting = self.cookie_setup.is_some();
                    let connect = ui
                        .add_enabled_ui(!connecting, |ui| {
                            animated_button(
                                ui,
                                egui::Button::new(if connecting {
                                    "Connecting…"
                                } else {
                                    "Connect browser…"
                                }),
                            )
                        })
                        .inner;
                    if connect.clicked() {
                        self.connect_browser(ctx);
                    }
                    let checking = self.cookie_check.is_some();
                    let check = ui
                        .add_enabled_ui(!checking, |ui| {
                            animated_button(
                                ui,
                                egui::Button::new(if checking {
                                    "Checking…"
                                } else {
                                    "Check connection"
                                }),
                            )
                        })
                        .inner;
                    if check.clicked() {
                        self.reload_cookie_status(ctx);
                    }
                    // a popup opened from Settings (setup already completed once)
                    // may be left without fixing the connection; first-run may not.
                    if self.cookie_popup_forced
                        && self.preferences.cookie_setup_completed
                        && animated_button(ui, egui::Button::new("Close")).clicked()
                    {
                        close = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let next = ui
                            .add_enabled_ui(
                                matches!(
                                    self.cookie_status,
                                    CookieStatus::Connected | CookieStatus::SavedSession
                                ),
                                |ui| animated_button(ui, egui::Button::new("Continue")),
                            )
                            .inner;
                        if next.clicked() {
                            complete = true;
                        }
                    });
                });
                if complete {
                    self.complete_cookie_setup();
                } else if close {
                    self.cookie_popup_forced = false;
                }
            },
        );
    }

    /// settings' YouTube cookies section: connection status on Windows,
    /// cookie-source choices elsewhere.
    pub(in crate::app::ui) fn cookie_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(section_group_title("YouTube cookies"));
            #[cfg(windows)]
            if cookie_refresh_button(ui, self.cookie_status == CookieStatus::Checking).clicked() {
                self.reload_cookie_status(ui.ctx());
            }
        });
        #[cfg(windows)]
        {
            if self.cookie_status == CookieStatus::Unknown {
                self.reload_cookie_status(ui.ctx());
            }
            cookie_status_indicator(ui, self.cookie_status, self.cookie_check_error.as_deref());
            let reconnect = ui
                .add_enabled_ui(self.cookie_setup.is_none(), |ui| {
                    animated_button(ui, egui::Button::new("Re-connect browser"))
                })
                .inner;
            if reconnect.gained_focus() {
                reconnect.scroll_to_me(None);
            }
            if reconnect.clicked() {
                self.cookie_popup_forced = true;
                self.reload_cookie_status(ui.ctx());
            }
        }
        #[cfg(not(windows))]
        {
            let before = self.preferences.cookies.clone();
            let cookies = egui::ComboBox::from_id_salt("playback_cookies")
                .selected_text(cookie_label(&self.preferences.cookies))
                .show_ui(ui, |ui| {
                    for source in [
                        CookieSource::DefaultBrowser,
                        CookieSource::Chrome,
                        CookieSource::Edge,
                        CookieSource::Firefox,
                        CookieSource::Brave,
                        CookieSource::File(Default::default()),
                        CookieSource::None,
                    ] {
                        let label = cookie_label(&source);
                        if ui
                            .selectable_label(
                                cookie_label(&self.preferences.cookies) == label,
                                label,
                            )
                            .clicked()
                        {
                            self.preferences.cookies = source;
                        }
                    }
                });
            if cookies.response.gained_focus() {
                cookies.response.scroll_to_me(None);
            }
            #[cfg(test)]
            super::tests::record_settings_input(&cookies.response, ui.clip_rect());
            if let CookieSource::File(path) = &mut self.preferences.cookies {
                let mut text = path.to_string_lossy().into_owned();
                let input = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text("Netscape cookies file")
                        .desired_width(f32::INFINITY),
                );
                #[cfg(test)]
                super::tests::record_settings_input(&input, ui.clip_rect());
                if input.gained_focus() {
                    ui.scroll_to_rect(input.interact_rect, None);
                }
                if input.changed() {
                    *path = text.into();
                }
            }
            if self.preferences.cookies != before {
                self.save_preferences();
            }
        }
    }
}
