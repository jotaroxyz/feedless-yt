use super::super::{FeedlessApp, Screen, HEADER_HEIGHT};
use super::icons::{gear_glyph, logout_glyph};
use super::widgets::{animated_button, avatar, hover_amount};
use crate::design::tokens::{
    AVATAR, FONT_SMALL, FONT_TITLE, LOGO_HEIGHT, SPACE_MD, SPACE_SM, SPACE_XS,
};
use eframe::egui::{self, Color32, Stroke, Vec2};

#[derive(Clone, Copy)]
pub(in crate::app::ui) enum ProfileMenuAction {
    Settings,
    Logout,
}

impl FeedlessApp {
    pub(crate) fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .exact_height(HEADER_HEIGHT)
            .show(ctx, |ui| {
                if self.modal_visible() {
                    ui.disable();
                }
                ui.horizontal_centered(|ui| {
                    let (logo_name, logo_bytes) = if ui.visuals().dark_mode {
                        (
                            "header logo dark",
                            include_bytes!("../../../assets/header-logo-dark.png").as_slice(),
                        )
                    } else {
                        (
                            "header logo",
                            include_bytes!("../../../assets/header-logo.png").as_slice(),
                        )
                    };
                    if self
                        .header_logo
                        .as_ref()
                        .is_some_and(|logo| logo.name() != logo_name)
                    {
                        self.header_logo = None;
                    }
                    // read before the logo borrow below, which lasts through the layout.
                    let playing = self.playing().is_some();
                    let logo = self.header_logo.get_or_insert_with(|| {
                        let image = image::load_from_memory(logo_bytes)
                            .expect("bundled header logo")
                            .into_rgba8();
                        ctx.load_texture(
                            logo_name,
                            egui::ColorImage::from_rgba_unmultiplied(
                                [image.width() as usize, image.height() as usize],
                                image.as_raw(),
                            ),
                            egui::TextureOptions::LINEAR
                                .with_mipmap_mode(Some(egui::TextureFilter::Linear)),
                        )
                    });
                    let title = ui.painter().layout_no_wrap(
                        "Feedless".into(),
                        egui::FontId::new(FONT_TITLE, egui::FontFamily::Name("Signika".into())),
                        ui.visuals().text_color(),
                    );
                    let version = ui.painter().layout_no_wrap(
                        concat!("v", env!("CARGO_PKG_VERSION")).into(),
                        egui::FontId::proportional(FONT_SMALL),
                        ui.visuals().weak_text_color(),
                    );
                    let logo_size = Vec2::new(LOGO_HEIGHT * logo.aspect_ratio(), LOGO_HEIGHT);
                    let gap = SPACE_XS;
                    let version_width = version.mesh_bounds.width() + gap;
                    let reserved = if self.screen == Screen::Feed {
                        AVATAR + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                    let width = (version_width + logo_size.x + gap + title.mesh_bounds.width())
                        .min((ui.available_width() - reserved).max(0.0));
                    let back_to_feed = (playing || self.watch_history_open) && ui.is_enabled();
                    let (brand, response) = ui.allocate_exact_size(
                        Vec2::new(width, title.size().y.max(logo_size.y)),
                        if back_to_feed {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    let response = if back_to_feed {
                        response.on_hover_cursor(egui::CursorIcon::PointingHand)
                    } else {
                        response
                    };
                    if back_to_feed {
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                "back to feed",
                            )
                        });
                    } else {
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Label,
                                true,
                                concat!("Feedless, version ", env!("CARGO_PKG_VERSION")),
                            )
                        });
                    }
                    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(brand));
                    let logo_rect = egui::Rect::from_min_size(
                        egui::pos2(brand.left(), brand.center().y - logo_size.y / 2.0),
                        logo_size,
                    );
                    painter.image(
                        logo.id(),
                        logo_rect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    let title_pos = egui::pos2(
                        logo_rect.right() + gap - title.mesh_bounds.left(),
                        brand.center().y - title.mesh_bounds.center().y,
                    );
                    let title_bounds = title.mesh_bounds.translate(title_pos.to_vec2());
                    painter.galley(title_pos, title, ui.visuals().text_color());
                    painter.galley(
                        egui::pos2(
                            title_bounds.right() + gap - version.mesh_bounds.left(),
                            title_bounds.bottom() - version.mesh_bounds.bottom(),
                        ),
                        version,
                        ui.visuals().weak_text_color(),
                    );
                    if back_to_feed && response.has_focus() {
                        painter.rect_stroke(
                            brand.expand(2.0),
                            4.0,
                            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
                        );
                    }
                    if back_to_feed && response.clicked() {
                        self.close_player();
                        self.watch_history_open = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                        self.profile_open = false;
                    }
                    if self.screen != Screen::Feed {
                        self.profile_open = false;
                        return;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.profile_menu(ui, ctx);
                    });
                });
            });
    }

    pub(in crate::app::ui) fn profile_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (avatar_rect, response) = ui.allocate_exact_size(
            Vec2::splat(AVATAR),
            if ui.is_enabled() {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                format!("Profile menu: {}", self.profile.name),
            )
        });
        let texture = self
            .profile
            .photo_url
            .as_deref()
            .and_then(|url| self.images.get(ctx, url));
        avatar(ui, avatar_rect, texture.as_ref(), &self.profile.name, 16.0);
        if ui.is_rect_visible(avatar_rect) {
            let amount = hover_amount(ui, response.id, response.hovered());
            let amount = if response.is_pointer_button_down_on() {
                1.0
            } else {
                amount
            };
            if amount > 0.0 {
                ui.painter().circle_filled(
                    avatar_rect.center(),
                    21.0,
                    ui.visuals().hyperlink_color.gamma_multiply(0.12 * amount),
                );
            }
            if amount > 0.0 || response.has_focus() {
                ui.painter().circle_stroke(
                    avatar_rect.center(),
                    23.0,
                    Stroke::new(
                        1.0_f32,
                        ui.visuals()
                            .hyperlink_color
                            .gamma_multiply(if response.has_focus() {
                                1.0
                            } else {
                                0.65 * amount
                            }),
                    ),
                );
            }
        }
        let popup_id = ui.make_persistent_id("profile_menu");
        if response.clicked() {
            ui.memory_mut(|memory| memory.toggle_popup(popup_id));
        }
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::popup::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().item_spacing.y = 2.0;
                let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
                ui.set_width((200.0_f32.min(ctx.screen_rect().width() - 8.0) - margin).max(0.0));
                let widgets = &mut ui.style_mut().visuals.widgets;
                widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                widgets.inactive.bg_fill = Color32::TRANSPARENT;
                widgets.inactive.bg_stroke = Stroke::NONE;
                widgets.inactive.expansion = 0.0;
                for visuals in [&mut widgets.hovered, &mut widgets.active] {
                    visuals.bg_stroke = Stroke::NONE;
                    visuals.expansion = 0.0;
                }
                if profile_menu_button(ui, ProfileMenuAction::Settings, true).clicked() {
                    self.open_settings(ctx);
                    ui.memory_mut(|memory| memory.close_popup());
                }
                ui.add(egui::Separator::default().spacing(SPACE_SM));
                if profile_menu_button(ui, ProfileMenuAction::Logout, !self.busy()).clicked() {
                    self.logout();
                    ui.memory_mut(|memory| memory.close_popup());
                }
            },
        );
        self.profile_open = ui.memory(|memory| memory.is_popup_open(popup_id));
        #[cfg(windows)]
        {
            // the native player clips this rect out instead of hiding.
            self.profile_popup_rect = if self.profile_open {
                egui::containers::AreaState::load(ui.ctx(), popup_id).map(|state| state.rect())
            } else {
                None
            };
        }
        response.on_hover_text(&self.profile.name);
    }
}

pub(in crate::app::ui) fn profile_menu_button(
    ui: &mut egui::Ui,
    action: ProfileMenuAction,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        ui.spacing_mut().button_padding.x = SPACE_MD;
        let label = match action {
            ProfileMenuAction::Settings => "Settings",
            ProfileMenuAction::Logout => "Log out",
        };
        let color = match action {
            ProfileMenuAction::Settings => ui.visuals().text_color(),
            ProfileMenuAction::Logout => ui.visuals().error_fg_color,
        };
        let mut text = egui::text::LayoutJob::simple_singleline(
            label.into(),
            egui::TextStyle::Button.resolve(ui.style()),
            color,
        );
        // reserve icon space without changing the accessible button label.
        text.sections[0].leading_space = 24.0;
        let mut button = egui::Button::new(text).min_size(Vec2::new(ui.available_width(), 32.0));
        if !ui.is_enabled() {
            button = button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
        }
        let response = animated_button(ui, button).on_hover_cursor(egui::CursorIcon::PointingHand);
        let center = egui::pos2(
            response.rect.left() + ui.spacing().button_padding.x + 8.0,
            response.rect.center().y,
        );
        let painter = ui.painter();
        match action {
            ProfileMenuAction::Logout => logout_glyph(painter, center, color),
            ProfileMenuAction::Settings => gear_glyph(painter, center, color),
        }
        response
    })
    .inner
}
