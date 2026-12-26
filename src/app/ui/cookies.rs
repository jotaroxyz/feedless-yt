use super::super::FeedlessApp;
#[cfg(windows)]
use super::super::{CookieStatus, SessionKind};
#[cfg(windows)]
use super::icons::{cookie_refresh_button, cookie_status_indicator};
#[cfg(windows)]
use super::settings::settings_window_frame;
use super::widgets::section_group_title;
#[cfg(windows)]
use super::widgets::{animated_button, section_title};
#[cfg(not(windows))]
use crate::data::preferences::CookieSource;
#[cfg(windows)]
use crate::design::tokens::{SPACE_SM, SPACE_XS};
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
    #[cfg(windows)]
    pub(crate) fn session_popup(&mut self, ctx: &egui::Context) {
        let Some(session) = self.cookies.session.as_ref() else {
            return;
        };
        if !session.kind.is_visible() {
            return;
        }
        let kind = session.kind;
        let (heading, hint) = match kind {
            SessionKind::Login => (
                "Sign in with Google",
                "Complete sign-in in the browser window to load your feed and YouTube playback.",
            ),
            SessionKind::Connect => (
                "Sign in to YouTube",
                "Complete sign-in in the browser window to enable playback.",
            ),
            _ => return,
        };
        let screen = ctx.screen_rect();
        let width = (screen.width() - 48.0).clamp(1.0, 440.0);
        let level = super::super::popup::ModalLevel::over(self.settings_visible());
        let frame = settings_window_frame(&ctx.style());
        let login_url = (kind == SessionKind::Login)
            .then(|| self.work.login_url.clone())
            .flatten();
        let mut cancel = false;
        super::super::popup::show_modal(
            ctx,
            super::super::popup::ModalSpec {
                window_id: egui::Id::new("session_popup"),
                backdrop_id: egui::Id::new("session_backdrop"),
                title: heading,
                level,
                opacity: 1.0,
                frame,
                width,
            },
            |ui| {
                ui.label(section_title(heading));
                ui.add_space(SPACE_XS);
                ui.add(egui::Label::new(hint).wrap());
                if let Some(error) = self
                    .cookies
                    .session
                    .as_ref()
                    .and_then(|session| session.error.as_deref())
                {
                    ui.add_space(SPACE_XS);
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.add_space(SPACE_SM);
                ui.horizontal(|ui| {
                    if let Some(url) = &login_url {
                        if animated_button(ui, egui::Button::new("Copy Google sign-in link"))
                            .clicked()
                        {
                            ui.ctx().copy_text(url.clone());
                        }
                    }
                    if animated_button(ui, egui::Button::new("Cancel")).clicked() {
                        cancel = true;
                    }
                });
            },
        );
        if cancel {
            self.cancel_session(ctx);
        }
    }

    pub(in crate::app::ui) fn cookie_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(section_group_title("YouTube cookies"));
            #[cfg(windows)]
            if cookie_refresh_button(ui, self.cookies.status == CookieStatus::Checking).clicked() {
                self.reload_cookie_status(ui.ctx());
            }
        });
        #[cfg(windows)]
        {
            if self.cookies.status == CookieStatus::Unknown {
                self.reload_cookie_status(ui.ctx());
            }
            cookie_status_indicator(ui, self.cookies.status, self.cookies.check_error.as_deref());
            let connect = ui
                .add_enabled_ui(self.cookies.session.is_none(), |ui| {
                    animated_button(ui, egui::Button::new("Sign in to YouTube"))
                })
                .inner;
            if connect.gained_focus() {
                connect.scroll_to_me(None);
            }
            if connect.clicked() {
                self.start_connect(ui.ctx());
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
            if let CookieSource::File(path) = &mut self.preferences.cookies {
                let mut text = path.to_string_lossy().into_owned();
                let input = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .id(egui::Id::new("cookies_file"))
                        .hint_text("Netscape cookies file")
                        .desired_width(f32::INFINITY),
                );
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
