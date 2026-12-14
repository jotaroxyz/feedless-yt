use super::FeedlessApp;
use eframe::egui::{self, Color32, Id, Vec2};

pub(super) const BACKDROP_ALPHA: u8 = 184;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModalLevel {
    Base,
    Raised,
}

impl ModalLevel {
    fn backdrop_order(self) -> egui::Order {
        match self {
            Self::Base => egui::Order::Middle,
            Self::Raised => egui::Order::Foreground,
        }
    }

    fn window_order(self) -> egui::Order {
        match self {
            Self::Base => egui::Order::Foreground,
            Self::Raised => egui::Order::Tooltip,
        }
    }

    pub(super) fn over(visible: bool) -> Self {
        if visible {
            Self::Raised
        } else {
            Self::Base
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ModalSizing {
    Fixed { pos: egui::Pos2, size: Vec2 },
    Centered { width: f32 },
}

fn backdrop(ctx: &egui::Context, id: Id, level: ModalLevel, opacity: f32) {
    let screen = ctx.screen_rect();
    egui::Area::new(id)
        .fade_in(false)
        .order(level.backdrop_order())
        .constrain_to(screen)
        .sense(egui::Sense {
            focusable: false,
            ..egui::Sense::click()
        })
        .fixed_pos(screen.min)
        .movable(false)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::hover());
            ui.painter().rect_filled(
                rect,
                0.0,
                Color32::from_black_alpha(BACKDROP_ALPHA).gamma_multiply(opacity),
            );
        });
}

pub(super) struct ModalSpec<'a> {
    pub(super) window_id: Id,
    pub(super) backdrop_id: Id,
    pub(super) title: &'a str,
    pub(super) level: ModalLevel,
    pub(super) opacity: f32,
    pub(super) frame: egui::Frame,
    pub(super) sizing: ModalSizing,
}

pub(super) fn show_modal<R>(
    ctx: &egui::Context,
    spec: ModalSpec<'_>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<Option<R>>> {
    backdrop(ctx, spec.backdrop_id, spec.level, spec.opacity);
    let window = egui::Window::new(spec.title)
        .id(spec.window_id)
        .fade_in(false)
        .fade_out(false)
        .order(spec.level.window_order())
        .constrain(false)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .frame(spec.frame);
    let window = match spec.sizing {
        ModalSizing::Fixed { pos, size } => window.fixed_pos(pos).fixed_size(size),
        ModalSizing::Centered { .. } => window.anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO),
    };
    window.show(ctx, |ui| {
        if let ModalSizing::Centered { width } = spec.sizing {
            ui.set_width(width);
        }
        add_contents(ui)
    })
}

impl FeedlessApp {
    pub(super) fn modal_visible(&self) -> bool {
        #[cfg(windows)]
        {
            self.settings_visible() || self.cookie_popup_open()
        }
        #[cfg(not(windows))]
        {
            self.settings_visible()
        }
    }

    pub(super) fn popup_visible(&self) -> bool {
        self.profile_open || self.modal_visible()
    }

    #[cfg(windows)]
    pub(super) fn popup_occlusion_rect(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        let mut rects: Vec<egui::Rect> = Vec::new();
        let area_rect = |id: egui::Id| {
            egui::containers::AreaState::load(ctx, id).map(|state| state.rect().expand(8.0))
        };
        if self.settings_visible() {
            rects.extend(area_rect(egui::Id::new("settings_popup")));
        }
        #[cfg(windows)]
        if self.cookie_popup_open() {
            rects.extend(area_rect(egui::Id::new("cookie_setup_popup")));
        }
        if self.profile_open {
            rects.extend(self.profile_popup_rect.map(|rect| rect.expand(8.0)));
        }
        rects.into_iter().reduce(|a, b| a.union(b))
    }
}

#[cfg(test)]
mod tests {
    use super::{ModalLevel, BACKDROP_ALPHA};
    use crate::app::FeedlessApp;
    use eframe::egui;

    #[test]
    fn raised_backdrop_dims_the_base_window_instead_of_the_page() {
        assert_eq!(ModalLevel::Base.backdrop_order(), egui::Order::Middle);
        assert_eq!(ModalLevel::Base.window_order(), egui::Order::Foreground);
        assert_eq!(ModalLevel::Raised.backdrop_order(), egui::Order::Foreground);
        assert_eq!(ModalLevel::Raised.window_order(), egui::Order::Tooltip);
        assert_eq!(ModalLevel::over(false), ModalLevel::Base);
        assert_eq!(ModalLevel::over(true), ModalLevel::Raised);
        assert_eq!(BACKDROP_ALPHA, 184);
    }

    #[test]
    fn modal_visibility_covers_settings_and_the_cookie_popup() {
        let mut app = FeedlessApp::default();
        #[cfg(windows)]
        {
            app.preferences.cookie_setup_completed = true;
            app.workspace.session =
                Some(crate::feed::auth::Session::new("synthetic-session".into()));
        }
        assert!(!app.modal_visible());
        assert!(!app.popup_visible());
        app.settings_open = true;
        assert!(app.modal_visible());
        app.settings_open = false;
        app.settings_visibility = 0.5;
        assert!(app.modal_visible(), "closing fade still blocks the page");
        app.settings_visibility = 0.0;
        app.profile_open = true;
        assert!(!app.modal_visible());
        assert!(app.popup_visible());
        #[cfg(windows)]
        {
            app.profile_open = false;
            app.cookies.popup_forced = true;
            assert!(app.modal_visible());
        }
    }
}
