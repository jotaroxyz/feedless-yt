#[cfg(windows)]
use super::CookieStatus;
use super::{FeedlessApp, Screen, HEADER_HEIGHT};
#[cfg(not(windows))]
use crate::stream::CookieSource;
use crate::{
    images,
    model::{
        abbreviated_count, creator_photo_url, format_duration, initials, video_details,
        video_thumbnail_url, watched_fraction_for, Subscription, Video,
    },
    theme::Theme,
};
use chrono::Utc;
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

const CARD_GAP: f32 = 18.0;
const FEED_PADDING: f32 = 24.0;
const FEED_HEADING_GAP: f32 = 9.0;
const TITLE_CARD_GAP: f32 = 9.0;
const WANT_MORE_LIMIT: usize = 2;
const FOR_YOU_LIMIT: usize = 10;

/// Player recommendations, latest first (published descending, video ID
/// ascending on ties, matching `model::sort_videos`): up to two from the
/// current channel, then up to ten from other channels. The playing video
/// is excluded from both.
fn player_recommendations<'a>(
    videos: &'a [Video],
    current: &Video,
) -> (Vec<&'a Video>, Vec<&'a Video>) {
    let same_channel =
        |other: &Video| !current.channel_id.is_empty() && other.channel_id == current.channel_id;
    let mut sorted: Vec<&Video> = videos
        .iter()
        .filter(|other| other.video_id != current.video_id)
        .collect();
    sorted.sort_by(|a, b| {
        b.published_at
            .cmp(&a.published_at)
            .then_with(|| a.video_id.cmp(&b.video_id))
    });
    let same = sorted
        .iter()
        .filter(|other| same_channel(other))
        .take(WANT_MORE_LIMIT)
        .copied()
        .collect();
    let others = sorted
        .iter()
        .filter(|other| !same_channel(other))
        .take(FOR_YOU_LIMIT)
        .copied()
        .collect();
    (same, others)
}

fn section_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("Signika".into()))
}

fn section_title(text: &str, size: f32) -> RichText {
    RichText::new(text).font(section_font(size)).strong()
}

fn settings_window_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::window(style).inner_margin(style.spacing.window_margin * 3.0)
}

fn hover_amount(ui: &egui::Ui, id: egui::Id, hovered: bool) -> f32 {
    if !ui.is_enabled() {
        return 0.0;
    }
    let progress =
        ui.ctx()
            .animate_bool_with_time(id.with("hover"), hovered, ui.style().animation_time);
    egui::emath::easing::quadratic_in_out(progress)
}

fn mix_stroke(from: Stroke, to: Stroke, amount: f32) -> Stroke {
    Stroke::new(
        egui::lerp(from.width..=to.width, amount),
        from.color.lerp_to_gamma(to.color, amount),
    )
}

fn mix_hover(widgets: &egui::style::Widgets, amount: f32) -> egui::style::WidgetVisuals {
    let from = widgets.inactive;
    let to = widgets.hovered;
    egui::style::WidgetVisuals {
        bg_fill: from.bg_fill.lerp_to_gamma(to.bg_fill, amount),
        weak_bg_fill: from.weak_bg_fill.lerp_to_gamma(to.weak_bg_fill, amount),
        bg_stroke: mix_stroke(from.bg_stroke, to.bg_stroke, amount),
        fg_stroke: mix_stroke(from.fg_stroke, to.fg_stroke, amount),
        rounding: from.rounding * (1.0 - amount) + to.rounding * amount,
        expansion: egui::lerp(from.expansion..=to.expansion, amount),
    }
}

fn hover_visuals(ui: &egui::Ui, response: &egui::Response) -> egui::style::WidgetVisuals {
    let amount = hover_amount(ui, response.id, response.hovered());
    if !ui.is_enabled()
        || response.has_focus()
        || response.is_pointer_button_down_on()
        || response.clicked()
    {
        *ui.style().interact(response)
    } else {
        mix_hover(&ui.visuals().widgets, amount)
    }
}

fn animated_button(ui: &mut egui::Ui, button: egui::Button<'_>) -> egui::Response {
    let widgets = ui.visuals().widgets.clone();
    // interaction is resolved before the pass from the previous widget rectangle.
    let previous = ui.ctx().read_response(ui.next_auto_id());
    if let Some(response) = &previous {
        if ui.is_rect_visible(response.rect) && ui.is_enabled() && response.enabled() {
            let visuals = hover_visuals(ui, response);
            let style = &mut ui.visuals_mut().widgets;
            style.inactive = visuals;
            style.hovered = visuals;
        }
    }
    let response = ui.add(button);
    if previous.is_none() && ui.is_rect_visible(response.rect) {
        hover_amount(ui, response.id, false);
    }
    ui.visuals_mut().widgets = widgets;
    if response.enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn with_scroll_hover<R>(
    ui: &mut egui::Ui,
    salt: egui::Id,
    show: impl FnOnce(&mut egui::Ui, &std::sync::Arc<egui::Style>) -> R,
) -> R {
    let style = ui.style().clone();
    let id = ui.make_persistent_id(salt).with(1);
    let previous = ui.ctx().read_response(id);
    if let Some(response) = &previous {
        if ui.is_rect_visible(response.rect) && ui.is_enabled() && response.enabled() {
            let amount = hover_amount(ui, id, response.hovered());
            let visuals = mix_hover(&style.visuals.widgets, amount);
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive = visuals;
            widgets.hovered = visuals;
            if style.spacing.scroll.floating {
                let opacity_amount = if response.is_pointer_button_down_on() || response.dragged() {
                    1.0
                } else {
                    amount
                };
                let outer = response
                    .rect
                    .with_min_x(ui.available_rect_before_wrap().left());
                let outer_amount =
                    hover_amount(ui, id.with("outer"), ui.rect_contains_pointer(outer));
                let scroll = &mut ui.spacing_mut().scroll;
                let handle = egui::lerp(
                    scroll.dormant_handle_opacity..=scroll.active_handle_opacity,
                    outer_amount,
                );
                let handle = egui::lerp(handle..=scroll.interact_handle_opacity, opacity_amount);
                let background = egui::lerp(
                    scroll.dormant_background_opacity..=scroll.active_background_opacity,
                    outer_amount,
                );
                let background = egui::lerp(
                    background..=scroll.interact_background_opacity,
                    opacity_amount,
                );
                scroll.dormant_handle_opacity = handle;
                scroll.active_handle_opacity = handle;
                scroll.interact_handle_opacity = handle;
                scroll.dormant_background_opacity = background;
                scroll.active_background_opacity = background;
                scroll.interact_background_opacity = background;
            }
        }
    }
    let result = show(ui, &style);
    ui.set_style(style);
    if previous.is_none() {
        if let Some(response) = ui.ctx().read_response(id) {
            if ui.is_rect_visible(response.rect) {
                hover_amount(ui, id, false);
                hover_amount(ui, id.with("outer"), false);
            }
        }
    }
    result
}

#[derive(Clone, Copy)]
struct VideoCardMetrics {
    title_size: f32,
    metadata_size: f32,
    initials_size: f32,
    title_rows: usize,
    metadata_rows: usize,
    avatar_size: f32,
    avatar_gap: f32,
    top_gap: f32,
    title_metadata_gap: f32,
    bottom_padding: f32,
    thumbnail_aspect: Vec2,
}

const VIDEO_CARD_METRICS: VideoCardMetrics = VideoCardMetrics {
    title_size: 15.0,
    metadata_size: 12.0,
    initials_size: 13.0,
    title_rows: 2,
    metadata_rows: 1,
    avatar_size: 36.0,
    avatar_gap: 12.0,
    top_gap: 8.0,
    title_metadata_gap: 3.0,
    bottom_padding: 5.0,
    thumbnail_aspect: Vec2::new(16.0, 9.0),
};

impl VideoCardMetrics {
    fn image_height(self, width: f32) -> f32 {
        width * self.thumbnail_aspect.y / self.thumbnail_aspect.x
    }

    fn text_gutter(self) -> f32 {
        self.avatar_size + self.avatar_gap
    }

    fn body_height(self, ctx: &egui::Context) -> f32 {
        let text_height = ctx.fonts(|fonts| {
            // round wrapped rows up; egui rounds a single-row galley to the nearest ui point.
            let title_height = fonts
                .row_height(&egui::FontId::proportional(self.title_size))
                .ceil()
                * self.title_rows as f32;
            let metadata_row = fonts.row_height(&egui::FontId::proportional(self.metadata_size));
            let metadata_height = if self.metadata_rows == 1 {
                metadata_row.round()
            } else {
                metadata_row.ceil() * self.metadata_rows as f32
            };
            title_height + self.title_metadata_gap + metadata_height
        });
        self.top_gap + self.avatar_size.max(text_height) + self.bottom_padding
    }

    fn height(self, ctx: &egui::Context, width: f32) -> f32 {
        self.image_height(width) + self.body_height(ctx)
    }
}

#[derive(Clone, Copy)]
enum ProfileMenuAction {
    Settings,
    Logout,
}

impl FeedlessApp {
    pub(super) fn central_panel(&mut self, ctx: &egui::Context) {
        let feed = self.screen == Screen::Feed && self.playing.is_none();
        let mut frame = egui::Frame::central_panel(&ctx.style());
        if feed {
            frame.inner_margin = egui::Margin::ZERO;
        }
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            if self.modal_visible() {
                ui.disable();
            } else {
                if let Some(error) = &self.error {
                    alert(ui, error, true);
                }
                if let Some(error) = &self.preference_error {
                    alert(ui, error, true);
                }
                if let Some(notice) = &self.notice {
                    alert(ui, notice, false);
                }
            }
            match self.screen {
                Screen::Login => self.login_view(ui),
                Screen::Feed => self.feed_view(ui, ctx),
            }
        });
    }

    fn login_view(&mut self, ui: &mut egui::Ui) {
        centered(ui, |ui| {
            ui.add_space(80.0);
            brand(ui);
            ui.add_space(20.0);
            ui.label(
                RichText::new("Your feed, intentionally smaller")
                    .size(27.0)
                    .strong(),
            );
            ui.label("Sign in to choose which subscribed channels appear here.");
            ui.add_space(22.0);
            if self.busy() {
                ui.spinner();
                ui.label("Waiting for Google sign-in…");
            } else if ui
                .add_enabled_ui(self.client.is_some(), |ui| {
                    primary_button(ui, "Log in with Google")
                })
                .inner
            {
                self.login();
            }
            ui.add_space(10.0);
            if self.cleanup_pending
                && !self.busy()
                && secondary_button(ui, "Retry clearing saved data")
            {
                self.cleanup_pending = false;
                self.start_logout(None);
            }
        });
    }

    pub(super) fn header(&mut self, ctx: &egui::Context) {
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
                            include_bytes!("../../assets/header-logo-dark.png").as_slice(),
                        )
                    } else {
                        (
                            "header logo",
                            include_bytes!("../../assets/header-logo.png").as_slice(),
                        )
                    };
                    if self
                        .header_logo
                        .as_ref()
                        .is_some_and(|logo| logo.name() != logo_name)
                    {
                        self.header_logo = None;
                    }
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
                        egui::FontId::new(24.0, egui::FontFamily::Name("Signika".into())),
                        ui.visuals().text_color(),
                    );
                    let version = ui.painter().layout_no_wrap(
                        concat!("v", env!("CARGO_PKG_VERSION")).into(),
                        egui::FontId::proportional(12.0),
                        ui.visuals().weak_text_color(),
                    );
                    let logo_size = Vec2::new(27.0 * logo.aspect_ratio(), 27.0);
                    let gap = 4.0;
                    let version_width = version.mesh_bounds.width() + gap;
                    let reserved = if self.screen == Screen::Feed {
                        42.0 + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                    let width = (version_width + logo_size.x + gap + title.mesh_bounds.width())
                        .min((ui.available_width() - reserved).max(0.0));
                    let back_to_feed =
                        (self.playing.is_some() || self.watch_history_open) && ui.is_enabled();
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

    fn profile_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (avatar, response) = ui.allocate_exact_size(
            Vec2::splat(42.0),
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
        if let Some(texture) = texture {
            egui::Image::new(&texture)
                .rounding(21.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter()
                .circle_filled(avatar.center(), 21.0, ui.visuals().selection.bg_fill);
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&self.profile.name),
                egui::FontId::proportional(16.0),
                ui.visuals().selection.stroke.color,
            );
        }
        if ui.is_rect_visible(avatar) {
            let amount = hover_amount(ui, response.id, response.hovered());
            let amount = if response.is_pointer_button_down_on() {
                1.0
            } else {
                amount
            };
            if amount > 0.0 {
                ui.painter().circle_filled(
                    avatar.center(),
                    21.0,
                    ui.visuals().hyperlink_color.gamma_multiply(0.12 * amount),
                );
            }
            if amount > 0.0 || response.has_focus() {
                ui.painter().circle_stroke(
                    avatar.center(),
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
                ui.add(egui::Separator::default().spacing(8.0));
                if profile_menu_button(ui, ProfileMenuAction::Logout, !self.busy()).clicked() {
                    self.logout();
                    ui.memory_mut(|memory| memory.close_popup());
                }
            },
        );
        self.profile_open = ui.memory(|memory| memory.is_popup_open(popup_id));
        #[cfg(target_os = "windows")]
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

    fn feed_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(video) = self.playing.clone() {
            self.player_page(ui, ctx, &video);
            return;
        }
        if self.watch_history_open {
            self.watch_history_page(ui, ctx);
            return;
        }
        let rect = ui.available_rect_before_wrap();
        ui.scope_builder(
            egui::UiBuilder::new().id_salt("feed").max_rect(rect),
            |ui| {
                self.feed_grid(ui, ctx);
            },
        );
    }

    fn player_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, video: &Video) {
        let available = ui.available_rect_before_wrap();
        let content = content_rect(available, ctx);
        // the scroll area spans the full width like the feed, so its
        // scrollbar sits at the window's right edge; the content stays
        // capped and centered inside it, scrollbar gutter included.
        let inner_width =
            (content.width() - egui::style::ScrollStyle::solid().allocated_width()).max(0.0);
        let left_offset = content.left() - available.left();
        let (same, others) = player_recommendations(&self.videos, video);
        let mut retry = false;
        let mut clicked = None;
        // the whole page scrolls as one area; the player moves with it.
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("player_page")
                .max_rect(available),
            |ui| {
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(("player_page", &video.video_id))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .max_height(content.height())
                    .show(ui, |ui| {
                        let inner = egui::Rect::from_min_size(
                            ui.max_rect().min + Vec2::new(left_offset, 0.0),
                            Vec2::new(inner_width, ui.max_rect().height()),
                        );
                        let body = ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("player_content")
                                .max_rect(inner),
                            |ui| {
                                let width = ui.available_width().max(0.0);
                                let left_width = (width - CARD_GAP).max(0.0) * 0.7;
                                let right_width = (width - CARD_GAP - left_width).max(0.0);
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                                    ui.vertical(|ui| {
                                        ui.set_width(left_width);
                                        // gaps below are explicit add_space values.
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let title = ui.painter().layout_job(card_text_job(
                                            &video.title,
                                            left_width,
                                            2,
                                            22.0,
                                            ui.visuals().text_color(),
                                        ));
                                        // below the media: 7 pt gap, title, 9 pt gap,
                                        // and the 42 pt channel row; the retry
                                        // button gets its own reserve when shown.
                                        let reserve =
                                            58.0 + if self.error.is_some() { 36.0 } else { 0.0 };
                                        let height = (left_width * 9.0 / 16.0).min(
                                            (content.height() - title.size().y - reserve).max(0.0),
                                        );
                                        let (slot, _) = ui.allocate_exact_size(
                                            Vec2::new(left_width, height),
                                            egui::Sense::hover(),
                                        );
                                        let bounds = egui::Rect::from_center_size(
                                            slot.center(),
                                            Vec2::new(height * 16.0 / 9.0, height),
                                        );
                                        self.player_bounds = Some(bounds);
                                        // matches the 8 pt thumbnail radius; the player
                                        // page clips its stage to the same radius
                                        // (square again in fullscreen).
                                        ui.painter().rect_filled(
                                            bounds,
                                            8.0,
                                            ui.visuals().panel_fill,
                                        );
                                        if self
                                            .playback
                                            .as_ref()
                                            .is_some_and(|state| state.result.is_some())
                                        {
                                            ui.scope_builder(
                                                egui::UiBuilder::new().max_rect(bounds),
                                                |ui| {
                                                    ui.centered_and_justified(|ui| {
                                                        ui.spinner();
                                                    });
                                                },
                                            );
                                        }
                                        ui.add_space(7.0);
                                        ui.label(title);
                                        ui.add_space(9.0);
                                        ui.horizontal(|ui| {
                                            let (avatar, _) = ui.allocate_exact_size(
                                                Vec2::splat(42.0),
                                                egui::Sense::hover(),
                                            );
                                            let texture =
                                                creator_photo_url(video, &self.subscriptions)
                                                    .and_then(|url| self.images.get(ctx, url));
                                            if let Some(texture) = texture {
                                                egui::Image::new(&texture)
                                                    .rounding(21.0)
                                                    .paint_at(ui, avatar);
                                            } else {
                                                ui.painter().circle_filled(
                                                    avatar.center(),
                                                    21.0,
                                                    ui.visuals().selection.bg_fill,
                                                );
                                                ui.painter().text(
                                                    avatar.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    initials(&video.channel_title),
                                                    egui::FontId::proportional(16.0),
                                                    ui.visuals().selection.stroke.color,
                                                );
                                            }
                                            ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 5.0;
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&video.channel_title)
                                                            .size(16.0)
                                                            .strong(),
                                                    )
                                                    .truncate(),
                                                );
                                                let subscribers = self
                                                    .playback
                                                    .as_ref()
                                                    .and_then(|state| state.subscriber_count)
                                                    .map(|count| {
                                                        format!(
                                                            "{} subscribers",
                                                            abbreviated_count(count)
                                                        )
                                                    });
                                                ui.add(egui::Label::new(
                                                    RichText::new(
                                                        subscribers
                                                            .as_deref()
                                                            .unwrap_or("Subscribers unavailable"),
                                                    )
                                                    .size(12.0)
                                                    .weak(),
                                                ));
                                            });
                                        });
                                        if self.error.is_some() {
                                            retry = secondary_button(ui, "Retry playback");
                                        }
                                    });
                                    ui.vertical(|ui| {
                                        ui.set_width(right_width);
                                        ui.spacing_mut().item_spacing.y = CARD_GAP;
                                        for (heading, videos) in
                                            [("Want more?", &same), ("For you", &others)]
                                        {
                                            ui.spacing_mut().item_spacing.y = TITLE_CARD_GAP;
                                            ui.label(section_title(heading, 22.0));
                                            ui.spacing_mut().item_spacing.y = CARD_GAP;
                                            for other in videos.iter() {
                                                let photo =
                                                    creator_photo_url(other, &self.subscriptions);
                                                if video_card(
                                                    ui,
                                                    other,
                                                    photo,
                                                    &mut self.images,
                                                    right_width,
                                                    watched_fraction_for(
                                                        &self.watch_progress,
                                                        other,
                                                    ),
                                                ) {
                                                    clicked = Some((*other).clone());
                                                }
                                            }
                                        }
                                    });
                                });
                            },
                        );
                        ui.expand_to_include_rect(body.response.rect);
                    });
                #[cfg(test)]
                tests::record_scroll(ctx, &scroll);
                #[cfg(not(test))]
                let _ = &scroll;
            },
        );
        if retry {
            self.start_stream(video, ctx);
        }
        if let Some(video) = clicked {
            self.open_video(&video, ctx);
        }
    }

    /// watched videos, most recent first; fresh feed metadata preferred
    /// over the stored snapshot when the video is still in the feed.
    fn history_videos(&self) -> Vec<Video> {
        self.watch_history
            .iter()
            .map(|watched| {
                self.videos
                    .iter()
                    .find(|video| video.video_id == watched.video_id)
                    .unwrap_or(watched)
                    .clone()
            })
            .collect()
    }

    fn feed_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut clicked = None;
        let mut show_full_history = false;
        let scroll_style = ui.spacing().scroll;
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        let available = ui.available_rect_before_wrap();
        let content = content_rect(available, ctx);
        let available_width =
            (content.width() - ui.spacing().scroll.allocated_width() - 2.0 * FEED_PADDING).max(0.0);
        let left_padding = content.left() - available.left() + FEED_PADDING;
        let (columns, width) = grid_layout(available_width);
        let history_videos = self.history_videos();
        let feed_indices: Vec<usize> = self
            .videos
            .iter()
            .enumerate()
            .filter(|(_, video)| {
                !self
                    .watch_history
                    .iter()
                    .any(|watched| watched.video_id == video.video_id)
            })
            .map(|(index, _)| index)
            .collect();
        let rows = if self.selected_channels.is_empty() {
            0
        } else {
            feed_indices.len().div_ceil(columns)
        };
        let card_height = VIDEO_CARD_METRICS.height(ctx, width);
        let has_history = !history_videos.is_empty();
        // the shelf row holds cards only (no scrollbar); overflow gets a
        // Show-all button in the last visible slot instead.
        let history_row_height = card_height;
        let history_heading = ui.painter().layout_no_wrap(
            "Watch history".into(),
            section_font(22.0),
            ui.visuals().strong_text_color(),
        );
        let feed_heading = ui.painter().layout_no_wrap(
            "For you".into(),
            section_font(22.0),
            ui.visuals().strong_text_color(),
        );
        let headings_height: f32 = [
            has_history.then_some(history_heading.size().y),
            Some(feed_heading.size().y),
        ]
        .into_iter()
        .flatten()
        .sum();
        let history_block = if has_history {
            history_row_height + CARD_GAP
        } else {
            0.0
        };
        let prefix = FEED_PADDING
            + headings_height
            + history_block
            + CARD_GAP
            + if has_history { FEED_HEADING_GAP } else { 0.0 };
        let pitch = card_height + CARD_GAP;
        let height = prefix + (rows as f32 * pitch - CARD_GAP).max(0.0) + FEED_PADDING;
        // clamp before laying out the visible rows.
        let scroll_id = ui.make_persistent_id(egui::Id::new("scroll_area"));
        let card_size = Vec2::new(width, card_height);
        let resized = ui.data_mut(|data| {
            let previous =
                data.get_temp_mut_or_insert_with(scroll_id.with("card_size"), || card_size);
            std::mem::replace(previous, card_size) != card_size
        });
        if resized {
            // grid cells use the previous pass's sizes; settle them before painting a resize.
            ctx.request_discard("feed card size changed");
        }
        if rows > 0 {
            if let Some(mut state) = egui::scroll_area::State::load(ctx, scroll_id) {
                state.offset.y = state
                    .offset
                    .y
                    .clamp(0.0, (height - ui.available_height()).max(0.0));
                state.store(ctx, scroll_id);
            }
        }
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = CARD_GAP;
        let mut layout_offset = 0.0;
        let scroll = with_scroll_hover(ui, egui::Id::new("scroll_area"), |ui, style| {
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    layout_offset = viewport.min.y;
                    ui.set_style(style.clone());
                    ui.set_min_height(height);
                    let content = egui::Rect::from_min_size(
                        ui.max_rect().min + Vec2::new(left_padding, FEED_PADDING),
                        Vec2::new(available_width, (height - 2.0 * FEED_PADDING).max(0.0)),
                    );
                    let body = ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt("feed_content")
                            .max_rect(content),
                        |ui| {
                            if has_history {
                                ui.label(history_heading.clone());
                                let history_bottom = FEED_PADDING
                                    + history_heading.size().y
                                    + history_row_height
                                    + CARD_GAP;
                                if viewport.max.y > FEED_PADDING && viewport.min.y < history_bottom
                                {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = CARD_GAP;
                                        let overflow = history_videos.len() > columns;
                                        let visible = if overflow {
                                            columns.saturating_sub(1)
                                        } else {
                                            history_videos.len()
                                        };
                                        for video in &history_videos[..visible] {
                                            let creator_photo =
                                                creator_photo_url(video, &self.subscriptions);
                                            if video_card(
                                                ui,
                                                video,
                                                creator_photo,
                                                &mut self.images,
                                                width,
                                                watched_fraction_for(&self.watch_progress, video),
                                            ) {
                                                clicked = Some(video.clone());
                                            }
                                        }
                                        if overflow
                                            && show_all_history_button(
                                                ui,
                                                width,
                                                VIDEO_CARD_METRICS.image_height(width),
                                                history_videos.len() - visible,
                                            )
                                        {
                                            show_full_history = true;
                                        }
                                    });
                                } else {
                                    ui.allocate_space(Vec2::new(
                                        available_width,
                                        history_row_height,
                                    ));
                                }
                                ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                            }
                            ui.label(feed_heading.clone());
                            ui.spacing_mut().item_spacing.y = CARD_GAP;
                            if self.selected_channels.is_empty() {
                                empty_state(
                                    ui,
                                    "Choose channels to shape your feed.",
                                    "Open Settings from your profile to get started.",
                                );
                                return;
                            }
                            if self.busy() && self.videos.is_empty() {
                                centered(ui, |ui| {
                                    ui.add_space(120.0);
                                    ui.spinner();
                                    ui.label("Loading your selected channels…");
                                });
                                return;
                            }
                            if feed_indices.is_empty() {
                                if !has_history {
                                    empty_state(
                                        ui,
                                        "No videos found yet.",
                                        "Press F5 or select another channel.",
                                    );
                                }
                                return;
                            }
                            let clip_margin = ui.visuals().clip_rect_margin;
                            let mut first = ((viewport.min.y - clip_margin - prefix).max(0.0)
                                / pitch)
                                .floor() as usize;
                            let mut last = ((viewport.max.y + clip_margin - prefix).max(0.0)
                                / pitch)
                                .ceil() as usize
                                + 1;
                            if last > rows {
                                first = rows.saturating_sub(last - first);
                                last = rows;
                            }
                            let range = first..last;
                            ui.add_space(first as f32 * pitch);
                            #[cfg(test)]
                            tests::record_rows(ui, range.clone(), columns, width, prefix);
                            egui::Grid::new("video_grid")
                                .num_columns(columns)
                                .start_row(range.start)
                                .spacing(Vec2::splat(CARD_GAP))
                                .show(ui, |ui| {
                                    let end = (range.end * columns).min(feed_indices.len());
                                    for (index, &video_index) in
                                        feed_indices[range.start * columns..end].iter().enumerate()
                                    {
                                        let video = &self.videos[video_index];
                                        let creator_photo =
                                            creator_photo_url(video, &self.subscriptions);
                                        if video_card(
                                            ui,
                                            video,
                                            creator_photo,
                                            &mut self.images,
                                            width,
                                            watched_fraction_for(&self.watch_progress, video),
                                        ) {
                                            clicked = Some(video.clone());
                                        }
                                        if (index + 1) % columns == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        },
                    );
                    ui.expand_to_include_rect(body.response.rect.expand(FEED_PADDING));
                })
        });
        if rows == 0
            && (layout_offset < 0.0
                || layout_offset > (scroll.content_size.y - scroll.inner_rect.height()).max(0.0))
        {
            // egui clamps after painting; use its corrected offset before display.
            ctx.request_discard("empty feed scroll offset out of bounds");
        }
        ui.spacing_mut().scroll = scroll_style;
        ui.spacing_mut().item_spacing.y = spacing;
        #[cfg(test)]
        tests::record_scroll(ctx, &scroll);
        if let Some(video) = clicked {
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
        if show_full_history {
            self.watch_history_open = true;
            ctx.request_repaint();
        }
    }

    fn watch_history_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut clicked = None;
        let scroll_style = ui.spacing().scroll;
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        let available = ui.available_rect_before_wrap();
        let content = content_rect(available, ctx);
        let available_width =
            (content.width() - ui.spacing().scroll.allocated_width() - 2.0 * FEED_PADDING).max(0.0);
        let left_padding = content.left() - available.left() + FEED_PADDING;
        let (columns, width) = grid_layout(available_width);
        let history = self.history_videos();
        let rows = history.len().div_ceil(columns);
        let card_height = VIDEO_CARD_METRICS.height(ctx, width);
        let heading = ui.painter().layout_no_wrap(
            "Watch history".into(),
            section_font(22.0),
            ui.visuals().strong_text_color(),
        );
        let pitch = card_height + CARD_GAP;
        let prefix = FEED_PADDING + heading.size().y + FEED_HEADING_GAP;
        let height = if rows == 0 {
            prefix + FEED_PADDING
        } else {
            prefix + rows as f32 * pitch - CARD_GAP + FEED_PADDING
        };
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = CARD_GAP;
        let scroll = with_scroll_hover(
            ui,
            egui::Id::new("watch_history_page_scroll"),
            |ui, style| {
                egui::ScrollArea::vertical()
                    .id_salt("watch_history_page")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_style(style.clone());
                        ui.set_min_height(height);
                        let content = egui::Rect::from_min_size(
                            ui.max_rect().min + Vec2::new(left_padding, FEED_PADDING),
                            Vec2::new(available_width, (height - 2.0 * FEED_PADDING).max(0.0)),
                        );
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .id_salt("watch_history_content")
                                .max_rect(content),
                            |ui| {
                                ui.label(heading.clone());
                                ui.spacing_mut().item_spacing.y = FEED_HEADING_GAP;
                                if history.is_empty() {
                                    ui.add_space(CARD_GAP);
                                    empty_state(ui, "No videos watched yet.", "");
                                    return;
                                }
                                #[cfg(test)]
                                tests::record_rows(ui, 0..rows, columns, width, prefix);
                                egui::Grid::new("watch_history_grid")
                                    .num_columns(columns)
                                    .spacing(Vec2::splat(CARD_GAP))
                                    .show(ui, |ui| {
                                        for (index, video) in history.iter().enumerate() {
                                            let creator_photo =
                                                creator_photo_url(video, &self.subscriptions);
                                            if video_card(
                                                ui,
                                                video,
                                                creator_photo,
                                                &mut self.images,
                                                width,
                                                watched_fraction_for(&self.watch_progress, video),
                                            ) {
                                                clicked = Some(video.clone());
                                            }
                                            if (index + 1) % columns == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            },
                        );
                    })
            },
        );
        ui.spacing_mut().scroll = scroll_style;
        ui.spacing_mut().item_spacing.y = spacing;
        #[cfg(test)]
        tests::record_scroll(ctx, &scroll);
        #[cfg(not(test))]
        let _ = &scroll;
        if let Some(video) = clicked {
            self.watch_history_open = false;
            self.open_video(&video, ctx);
            ctx.request_repaint();
        }
    }

    pub(super) fn settings_animation(&mut self, ctx: &egui::Context) {
        let id = egui::Id::new("settings_visibility");
        let pass = ctx.cumulative_pass_nr();
        let previous_pass = ctx.data_mut(|data| {
            let previous = data.get_temp::<u64>(id);
            data.insert_temp(id, pass);
            previous
        });
        if previous_pass != Some(pass) {
            // seed closed before the first opening; update and popup share one animation tick.
            let target = previous_pass.is_some() && self.settings_open;
            let progress = ctx.animate_bool_with_time(id, target, 0.2);
            self.settings_visibility = egui::emath::easing::quadratic_in_out(progress);
        }
        if self.settings_visibility != if self.settings_open { 1.0 } else { 0.0 } {
            ctx.request_repaint();
        }
    }

    pub(super) fn settings_popup(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        tests::reset_settings_records();
        self.settings_animation(ctx);
        if !self.settings_visible() {
            return;
        }
        let screen = ctx.screen_rect();
        let frame = settings_window_frame(&ctx.style());
        let size = (screen.size() - Vec2::splat(24.0) - frame.total_margin().sum())
            .min(Vec2::new(720.0, 640.0))
            .max(Vec2::splat(1.0));
        let id = egui::Id::new("settings_popup");
        let measured_size = egui::containers::AreaState::load(ctx, id)
            .map(|state| state.rect().size())
            .unwrap_or(size + frame.total_margin().sum());
        // a raised cookie popup dims this window, so its controls go inert
        // beneath it even while settings itself is open.
        #[cfg(windows)]
        let inert = !self.settings_open || self.cookie_popup_open();
        #[cfg(not(windows))]
        let inert = !self.settings_open;
        let popup = super::popup::show_modal(
            ctx,
            super::popup::ModalSpec {
                window_id: id,
                backdrop_id: egui::Id::new("settings_backdrop"),
                title: "Settings",
                level: super::popup::ModalLevel::Base,
                opacity: self.settings_visibility,
                frame: frame.multiply_with_opacity(self.settings_visibility),
                sizing: super::popup::ModalSizing::Fixed {
                    pos: screen.center() - measured_size * 0.5,
                    size,
                },
            },
            |ui| {
                ui.multiply_opacity(self.settings_visibility);
                // UiBuilder disables interaction without adding egui's disabled-color tint.
                ui.scope_builder(
                    egui::UiBuilder {
                        disabled: inert,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_min_width(size.x);
                        self.settings_view(ui, ctx);
                    },
                );
            },
        );
        if popup.is_some_and(|popup| (popup.response.rect.size() - measured_size).length() > 0.1) {
            ctx.request_discard("center settings using its measured content height");
        }
    }

    /// first-run modal: no close affordance, Continue only once a live probe
    /// returned signed-in cookies or a valid saved session exists.
    #[cfg(windows)]
    pub(super) fn cookie_setup_popup(&mut self, ctx: &egui::Context) {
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
        super::popup::show_modal(
            ctx,
            super::popup::ModalSpec {
                window_id: egui::Id::new("cookie_setup_popup"),
                backdrop_id: egui::Id::new("cookie_setup_backdrop"),
                title: "Connect your browser",
                level: super::popup::ModalLevel::over(self.settings_visible()),
                opacity: 1.0,
                frame,
                sizing: super::popup::ModalSizing::Centered { width },
            },
            |ui| {
                if let Some(error) = &self.error {
                    alert(ui, error, true);
                }
                if let Some(error) = &self.preference_error {
                    alert(ui, error, true);
                }
                if let Some(notice) = &self.notice {
                    alert(ui, notice, false);
                }
                ui.label(section_title("Connect your browser", 22.0));
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        "Feedless plays videos with the YouTube session signed in to your browser. Connect that browser once; Feedless only reads its YouTube cookies when you play a video and never asks for your password.",
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                for step in [
                    "1. Click Connect browser below. Feedless registers its connector and opens the extension folder and your browser's extensions page.",
                    "2. In that browser, enable Developer mode, click Load unpacked, and select the opened extension folder.",
                    "3. Sign in to YouTube in that browser profile, if you aren't signed in already.",
                    "4. Click Check connection. When it reports Connected, you can continue.",
                ] {
                    ui.add(egui::Label::new(step).wrap());
                    ui.add_space(4.0);
                }
                ui.add_space(4.0);
                cookie_status_indicator(ui, self.cookie_status, self.cookie_check_error.as_deref());
                ui.add_space(12.0);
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

    fn settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let close = ui
            .horizontal(|ui| {
                let width = ui.available_width();
                let close = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        settings_close_button(ui)
                    })
                    .inner;
                ui.put(
                    egui::Rect::from_center_size(
                        egui::pos2(close.rect.right() - width / 2.0, close.rect.center().y),
                        Vec2::new((width - 64.0).max(0.0), 32.0),
                    ),
                    egui::Label::new(section_title("Settings", 22.0)),
                );
                close.clicked()
            })
            .inner;
        if close {
            self.close_settings(ctx);
            ctx.request_repaint();
        }
        ui.add_space(12.0);
        ui.scope_builder(
            egui::UiBuilder {
                disabled: !self.settings_open,
                ..Default::default()
            },
            |ui| {
                with_scroll_hover(ui, egui::Id::new("settings_content"), |ui, style| {
                    egui::ScrollArea::vertical()
                        .id_salt("settings_content")
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_style(style.clone());
                            if let Some(error) = &self.error {
                                alert(ui, error, true);
                            }
                            if let Some(error) = &self.preference_error {
                                alert(ui, error, true);
                            }
                            if let Some(notice) = &self.notice {
                                alert(ui, notice, false);
                            }
                            let mut moved = None;
                            ui.columns(2, |columns| {
                                for (index, column) in columns.iter_mut().enumerate() {
                                    let selected = index == 0;
                                    column.horizontal(|ui| {
                                        ui.set_min_height(32.0);
                                        let mut heading = egui::text::LayoutJob::default();
                                        section_title(
                                            if selected {
                                                "Selected channels"
                                            } else {
                                                "Available channels"
                                            },
                                            18.0,
                                        )
                                        .append_to(
                                            &mut heading,
                                            ui.style(),
                                            egui::FontSelection::Default,
                                            egui::Align::BOTTOM,
                                        );
                                        RichText::new(if selected {
                                            " · click to remove"
                                        } else {
                                            " · click to add"
                                        })
                                        .weak()
                                        .append_to(
                                            &mut heading,
                                            ui.style(),
                                            egui::FontSelection::Default,
                                            egui::Align::BOTTOM,
                                        );
                                        ui.add(egui::Label::new(heading).wrap());
                                    });
                                    let scroll_style = column.spacing().scroll;
                                    column.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                                    let scroll = with_scroll_hover(
                                        column,
                                        egui::Id::new(("settings_channels", selected)),
                                        |ui, style| {
                                            egui::ScrollArea::vertical()
                                                .id_salt(("settings_channels", selected))
                                                .scroll_bar_visibility(
                                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                                )
                                                .max_height(240.0)
                                                .min_scrolled_height(48.0)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.set_style(style.clone());
                                                    for channel in self.subscriptions.iter().filter(
                                                        |channel| {
                                                            self.selected_channels
                                                                .contains(&channel.channel_id)
                                                                == selected
                                                        },
                                                    ) {
                                                        if settings_channel_row(
                                                            ui,
                                                            channel,
                                                            &mut self.images,
                                                            selected,
                                                        )
                                                        .clicked()
                                                        {
                                                            moved = Some((
                                                                channel.channel_id.clone(),
                                                                selected,
                                                            ));
                                                        }
                                                    }
                                                })
                                        },
                                    );
                                    column.spacing_mut().scroll = scroll_style;
                                    #[cfg(test)]
                                    tests::record_settings_scroll(selected, &scroll, column);
                                    #[cfg(not(test))]
                                    let _ = scroll;
                                }
                            });
                            if let Some((channel_id, selected)) = moved {
                                self.move_settings_channel(channel_id, selected);
                            }
                            ui.columns(2, |columns| {
                                let ui = &mut columns[0];
                                ui.label(section_title("Theme", 18.0));
                                for row in Theme::ALL.chunks(5) {
                                    ui.horizontal_wrapped(|ui| {
                                        for &theme in row {
                                            if theme_swatch(
                                                ui,
                                                theme,
                                                self.preferences.theme == theme,
                                            )
                                            .clicked()
                                            {
                                                self.set_theme(ctx, theme);
                                            }
                                        }
                                    });
                                }
                                let ui = &mut columns[1];
                                ui.label(section_title("Discord Rich Presence", 18.0));
                                let enabled = self.preferences.discord_presence;
                                if presence_switch(ui, enabled).clicked() {
                                    self.set_discord_presence(!enabled);
                                }
                                if enabled && self.presence_app_id.is_none() {
                                    ui.label(
                                        RichText::new(
                                            "Set FEEDLESS_DISCORD_APP_ID in .env or add discord_app_id.json beside the app",
                                        )
                                            .weak(),
                                    );
                                }
                            });
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                ui.label(section_title("YouTube cookies", 18.0));
                                #[cfg(windows)]
                                if cookie_refresh_button(
                                    ui,
                                    self.cookie_status == CookieStatus::Checking,
                                )
                                .clicked()
                                {
                                    self.reload_cookie_status(ctx);
                                }
                            });
                            #[cfg(windows)]
                            {
                                if self.cookie_status == CookieStatus::Unknown {
                                    self.reload_cookie_status(ctx);
                                }
                                cookie_status_indicator(
                                    ui,
                                    self.cookie_status,
                                    self.cookie_check_error.as_deref(),
                                );
                                let reconnect = ui
                                    .add_enabled_ui(self.cookie_setup.is_none(), |ui| {
                                        animated_button(
                                            ui,
                                            egui::Button::new("Re-connect browser"),
                                        )
                                    })
                                    .inner;
                                if reconnect.gained_focus() {
                                    reconnect.scroll_to_me(None);
                                }
                                if reconnect.clicked() {
                                    self.cookie_popup_forced = true;
                                    self.reload_cookie_status(ctx);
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
                                tests::record_settings_input(&cookies.response, ui.clip_rect());
                                if let CookieSource::File(path) = &mut self.preferences.cookies {
                                    let mut text = path.to_string_lossy().into_owned();
                                    let input = ui.add(
                                        egui::TextEdit::singleline(&mut text)
                                            .hint_text("Netscape cookies file")
                                            .desired_width(f32::INFINITY),
                                    );
                                    #[cfg(test)]
                                    tests::record_settings_input(&input, ui.clip_rect());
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
                        })
                });
            },
        );
    }
}

#[cfg(windows)]
fn cookie_refresh_button(ui: &mut egui::Ui, checking: bool) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::splat(24.0));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id("cookie_refresh"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    tests::record_cookie_refresh(&response, ui.clip_rect());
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
    let amount = hover_amount(ui, response.id, response.hovered());
    if amount > 0.0 {
        let visuals = if response.is_pointer_button_down_on() {
            &ui.visuals().widgets.active
        } else {
            &ui.visuals().widgets.hovered
        };
        ui.painter().rect(
            rect,
            6.0,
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
            6.0,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
    let center = rect.center();
    let stroke = Stroke::new(1.5_f32, ui.visuals().text_color());
    let start = if checking {
        (ui.ctx().input(|input| input.time) * 3.0 % (2.0 * std::f64::consts::PI)) as f32
    } else {
        -std::f32::consts::FRAC_PI_2
    };
    let sweep = 4.4_f32;
    let points: Vec<egui::Pos2> = (0..=14)
        .map(|step| center + Vec2::angled(start + step as f32 / 14.0 * sweep) * 6.5)
        .collect();
    ui.painter().add(egui::Shape::line(points, stroke));
    if !checking {
        let end_angle = start + sweep;
        let end = center + Vec2::angled(end_angle) * 6.5;
        let tangent = Vec2::angled(end_angle + std::f32::consts::FRAC_PI_2);
        let radial = Vec2::angled(end_angle);
        let base = end - tangent * 4.5;
        for wing in [base + radial * 2.8, base - radial * 2.8] {
            ui.painter().line_segment([end, wing], stroke);
        }
    } else {
        ui.painter()
            .circle_filled(center, 1.8, ui.visuals().weak_text_color());
    }
    response.on_hover_text("Refresh connection status")
}

#[cfg(windows)]
fn cookie_status_indicator(ui: &mut egui::Ui, status: CookieStatus, detail: Option<&str>) {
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
                painter.circle_stroke(center, 7.0, Stroke::new(1.5_f32, color));
                for sign in [1.0_f32, -1.0] {
                    painter.line_segment(
                        [
                            center + Vec2::new(-3.0, -3.0 * sign),
                            center + Vec2::new(3.0, 3.0 * sign),
                        ],
                        Stroke::new(1.5_f32, color),
                    );
                }
            }
            CookieStatus::Checking => {
                let start = (ui.ctx().input(|input| input.time) * 3.0
                    % (2.0 * std::f64::consts::PI)) as f32;
                let points: Vec<egui::Pos2> = (0..=12)
                    .map(|step| {
                        let angle = start + step as f32 / 12.0 * 4.2;
                        center + Vec2::angled(angle) * 6.0
                    })
                    .collect();
                painter.add(egui::Shape::line(points, Stroke::new(1.8_f32, color)));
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

#[cfg(not(windows))]
fn cookie_label(source: &CookieSource) -> &'static str {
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

fn settings_close_button(ui: &mut egui::Ui) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::splat(32.0));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id("settings_close"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    tests::record_close(&response, ui.clip_rect());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Close settings")
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let amount = hover_amount(ui, response.id, response.hovered());
    let pressed = response.is_pointer_button_down_on();
    let amount = if pressed { 1.0 } else { amount };
    if amount > 0.0 {
        let visuals = if pressed {
            &ui.visuals().widgets.active
        } else {
            &ui.visuals().widgets.hovered
        };
        ui.painter().rect(
            rect,
            6.0,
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
            6.0,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
    let center = rect.center();
    let stroke = Stroke::new(1.5_f32, ui.visuals().text_color());
    for y in [-6.0, 6.0] {
        ui.painter().line_segment(
            [center + Vec2::new(-6.0, y), center + Vec2::new(6.0, -y)],
            stroke,
        );
    }
    response.on_hover_text("Close settings")
}

fn settings_channel_row(
    ui: &mut egui::Ui,
    channel: &Subscription,
    images: &mut images::ImageCache,
    selected: bool,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 48.0));
    let response = ui
        .interact(
            rect,
            egui::Id::new(("settings_channel", &channel.channel_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    tests::record_channel(&channel.channel_id, &response, ui.clip_rect());
    let label = format!(
        "Move {} to {} channels",
        channel.title,
        if selected { "available" } else { "selected" },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        let visuals = hover_visuals(ui, &response);
        ui.painter().rect(
            rect,
            6.0,
            visuals.weak_bg_fill.lerp_to_gamma(
                Color32::BLACK,
                if ui.visuals().dark_mode { 0.45 } else { 0.08 },
            ),
            Stroke::NONE,
        );
        let avatar = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 24.0, rect.center().y),
            Vec2::splat(32.0),
        );
        if let Some(texture) = channel
            .thumbnail_url
            .as_deref()
            .and_then(|url| images.get(ui.ctx(), url))
        {
            egui::Image::new(&texture)
                .rounding(16.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter()
                .circle_filled(avatar.center(), 16.0, ui.visuals().selection.bg_fill);
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&channel.title),
                egui::FontId::proportional(13.0),
                ui.visuals().selection.stroke.color,
            );
        }
        let mut text = card_text_job(
            &channel.title,
            (rect.width() - 56.0).max(0.0),
            1,
            15.0,
            ui.visuals().text_color(),
        );
        if response.has_focus() {
            text.sections[0].format.underline = Stroke::new(1.0_f32, ui.visuals().text_color());
        }
        let text = ui.painter().layout_job(text);
        ui.painter().galley(
            egui::pos2(rect.left() + 48.0, rect.center().y - text.size().y / 2.0),
            text,
            ui.visuals().text_color(),
        );
    }
    response.on_hover_text(label)
}

fn theme_swatch(ui: &mut egui::Ui, theme: Theme, selected: bool) -> egui::Response {
    let palette = theme.palette();
    let (_, rect) = ui.allocate_space(Vec2::splat(44.0));
    let response = ui
        .interact(rect, egui::Id::new(("theme", theme)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    tests::record_theme(theme, &response, ui.clip_rect());
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let label = format!("{} theme", palette.name);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            ui.is_enabled(),
            selected,
            &label,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let amount = hover_amount(ui, response.id, response.hovered());
    let center = rect.center();
    ui.painter().circle_filled(center, 16.0, palette.background);
    let half = (0..=24)
        .map(|step| center + Vec2::angled(step as f32 * std::f32::consts::PI / 24.0) * 16.0)
        .collect();
    ui.painter().add(egui::Shape::convex_polygon(
        half,
        palette.accent,
        Stroke::NONE,
    ));
    ui.painter().circle_stroke(
        center,
        16.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    if selected || amount > 0.0 || response.is_pointer_button_down_on() {
        ui.painter().circle_stroke(
            center,
            19.0,
            Stroke::new(
                if selected { 2.0_f32 } else { 1.0_f32 },
                ui.visuals().hyperlink_color.gamma_multiply(
                    if selected || response.is_pointer_button_down_on() {
                        1.0
                    } else {
                        amount
                    },
                ),
            ),
        );
    }
    let description = if selected {
        format!("{label} (selected)")
    } else {
        label
    };
    if response.has_focus() {
        ui.painter().circle_stroke(
            center,
            21.0,
            Stroke::new(1.0_f32, ui.visuals().text_color()),
        );
        response.show_tooltip_text(description);
        response
    } else {
        response.on_hover_text(description)
    }
}

fn presence_switch(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(44.0, 24.0));
    let id = egui::Id::new("discord_presence_switch");
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(test)]
    tests::record_discord_toggle(&response, ui.clip_rect());
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            enabled,
            "Discord Rich Presence",
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = &ui.visuals().widgets.inactive;
    let fill = if enabled {
        ui.visuals().hyperlink_color
    } else {
        visuals.bg_fill
    };
    let fill = if ui.is_enabled() {
        fill
    } else {
        fill.gamma_multiply(0.5)
    };
    ui.painter().rect(rect, 12.0, fill, visuals.bg_stroke);
    let progress = ui
        .ctx()
        .animate_bool_with_time(id.with("knob"), enabled, 0.18);
    let eased = egui::emath::easing::quadratic_in_out(progress);
    let knob_x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), eased);
    ui.painter()
        .circle_filled(egui::pos2(knob_x, rect.center().y), 9.0, Color32::WHITE);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            14.0,
            Stroke::new(1.0_f32, ui.visuals().hyperlink_color),
        );
    }
    response.on_hover_text("Discord Rich Presence")
}

fn profile_menu_button(
    ui: &mut egui::Ui,
    action: ProfileMenuAction,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        ui.spacing_mut().button_padding.x = 12.0;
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
        let stroke = Stroke::new(1.5_f32, color);
        match action {
            ProfileMenuAction::Logout => {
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
            ProfileMenuAction::Settings => {
                painter.circle_stroke(center, 5.0, stroke);
                painter.circle_stroke(center, 2.0, stroke);
                for tooth in 0..8 {
                    let direction = Vec2::angled(tooth as f32 * std::f32::consts::TAU / 8.0);
                    painter
                        .line_segment([center + direction * 5.0, center + direction * 8.0], stroke);
                }
            }
        }
        response
    })
    .inner
}

fn centered(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(|ui| {
        content(ui);
    });
}

fn brand(ui: &mut egui::Ui) {
    ui.label(
        RichText::new("FEEDLESS")
            .size(16.0)
            .color(ui.visuals().hyperlink_color)
            .strong(),
    );
}

fn alert(ui: &mut egui::Ui, message: &str, error: bool) {
    let color = if error {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().hyperlink_color
    };
    ui.colored_label(color, message);
    ui.add_space(4.0);
}

fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    centered(ui, |ui| {
        ui.add_space(100.0);
        ui.label(RichText::new(title).size(24.0).strong());
        ui.label(RichText::new(body).weak());
    });
}

fn primary_button(ui: &mut egui::Ui, label: &str) -> bool {
    let fill = ui.visuals().selection.bg_fill;
    let text = RichText::new(label)
        .strong()
        .color(ui.visuals().selection.stroke.color);
    let response = ui.add_sized([220.0, 40.0], |ui: &mut egui::Ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = fill.lerp_to_gamma(widgets.hovered.fg_stroke.color, 0.12);
        widgets.active.weak_bg_fill = fill;
        animated_button(ui, egui::Button::new(text))
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.clicked()
}

fn secondary_button(ui: &mut egui::Ui, label: &str) -> bool {
    animated_button(ui, egui::Button::new(label)).clicked()
}

fn grid_layout(available: f32) -> (usize, f32) {
    let columns = (((available + CARD_GAP) / (260.0 + CARD_GAP)).floor() as usize).clamp(1, 4);
    (
        columns,
        ((available - CARD_GAP * (columns - 1) as f32) / columns as f32).max(0.0),
    )
}

fn content_rect(available: egui::Rect, ctx: &egui::Context) -> egui::Rect {
    let width = ctx
        .input(|input| input.viewport().monitor_size)
        .map_or(available.width(), |monitor| monitor.x * 0.8)
        .min(available.width());
    egui::Rect::from_center_size(available.center(), Vec2::new(width, available.height()))
}

fn card_text_job(
    text: &str,
    width: f32,
    rows: usize,
    size: f32,
    color: Color32,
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

fn show_all_history_button(ui: &mut egui::Ui, width: f32, height: f32, remaining: usize) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width, height),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            "Show all watch history",
        )
    });
    #[cfg(test)]
    tests::record_show_all_button(rect);
    if response.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, ui.visuals().faint_bg_color);
    if response.hovered() || response.has_focus() {
        painter.rect_stroke(
            rect,
            8.0,
            Stroke::new(2.0_f32, ui.visuals().hyperlink_color),
        );
    }
    painter.text(
        rect.center() + Vec2::new(0.0, -10.0),
        egui::Align2::CENTER_CENTER,
        format!("+{remaining}"),
        egui::FontId::proportional(20.0),
        ui.visuals().text_color(),
    );
    painter.text(
        rect.center() + Vec2::new(0.0, 14.0),
        egui::Align2::CENTER_CENTER,
        "Show all",
        egui::FontId::proportional(13.0),
        ui.visuals().weak_text_color(),
    );
    response.clicked()
}

fn video_card(
    ui: &mut egui::Ui,
    video: &Video,
    creator_photo: Option<&str>,
    images: &mut images::ImageCache,
    width: f32,
    watched_fraction: Option<f32>,
) -> bool {
    let metrics = VIDEO_CARD_METRICS;
    let image_height = metrics.image_height(width);
    let (_, rect) = ui.allocate_space(Vec2::new(width, metrics.height(ui.ctx(), width)));
    let image_rect = egui::Rect::from_min_size(rect.min, Vec2::new(width, image_height));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("video", &video.video_id)),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &video.title)
    });
    #[cfg(test)]
    tests::record_card(video, &response, ui.clip_rect());
    let thumbnail_hovered = response.hovered() && ui.rect_contains_pointer(image_rect);
    if thumbnail_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let texture = video_thumbnail_url(video).and_then(|url| images.get(ui.ctx(), &url));
        ui.painter()
            .rect_filled(image_rect, 8.0, ui.visuals().faint_bg_color);
        if let Some(texture) = texture {
            let size = texture.size_vec2();
            let scale = (image_rect.width() / size.x).min(image_rect.height() / size.y);
            let fitted = egui::Rect::from_center_size(image_rect.center(), size * scale);
            egui::Image::new(&texture)
                .rounding(8.0)
                .paint_at(ui, fitted);
        } else {
            ui.painter().text(
                image_rect.center(),
                egui::Align2::CENTER_CENTER,
                "▶",
                egui::FontId::proportional(34.0),
                ui.visuals().hyperlink_color,
            );
        }
        let amount = hover_amount(ui, response.id, thumbnail_hovered);
        if amount > 0.0 || response.has_focus() {
            ui.painter().rect_stroke(
                image_rect,
                8.0,
                Stroke::new(
                    2.0_f32,
                    ui.visuals()
                        .hyperlink_color
                        .gamma_multiply(if response.has_focus() { 1.0 } else { amount }),
                ),
            );
        }
        if let Some(fraction) = watched_fraction.filter(|f| *f > 0.0) {
            let fraction = fraction.clamp(0.0, 1.0);
            let bar_height = 4.0;
            let bar_rect = egui::Rect::from_min_size(
                egui::pos2(image_rect.left(), image_rect.bottom() - bar_height),
                Vec2::new(image_rect.width() * fraction, bar_height),
            );
            // bottom corners match the thumbnail's 8 pt radius; the right
            // corner is square unless the bar reaches the thumbnail edge.
            let rounding = egui::Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 8.0,
                se: if fraction >= 1.0 { 8.0 } else { 0.0 },
            };
            ui.painter().rect_filled(bar_rect, rounding, Color32::RED);
            #[cfg(test)]
            tests::record_progress_bar(video, bar_rect, fraction, rounding);
        }
        if let Some(duration) = video.duration {
            let galley = ui.painter().layout_no_wrap(
                format_duration(duration),
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
            let badge = egui::Rect::from_min_size(
                image_rect.right_bottom() - Vec2::splat(6.0) - galley.size() - Vec2::new(8.0, 4.0),
                galley.size() + Vec2::new(8.0, 4.0),
            );
            ui.painter()
                .rect_filled(badge, 3.0, Color32::from_black_alpha(220));
            ui.painter()
                .galley(badge.min + Vec2::new(4.0, 2.0), galley, Color32::WHITE);
        }
        let avatar = egui::Rect::from_min_size(
            rect.min + Vec2::new(0.0, image_height + metrics.top_gap),
            Vec2::splat(metrics.avatar_size),
        );
        if let Some(texture) = creator_photo.and_then(|url| images.get(ui.ctx(), url)) {
            egui::Image::new(&texture)
                .rounding(metrics.avatar_size / 2.0)
                .paint_at(ui, avatar);
        } else {
            ui.painter().circle_filled(
                avatar.center(),
                metrics.avatar_size / 2.0,
                ui.visuals().selection.bg_fill,
            );
            ui.painter().text(
                avatar.center(),
                egui::Align2::CENTER_CENTER,
                initials(&video.channel_title),
                egui::FontId::proportional(metrics.initials_size),
                ui.visuals().selection.stroke.color,
            );
        }
        let text_width = (width - metrics.text_gutter()).max(0.0);
        let title = ui.painter().layout_job(card_text_job(
            &video.title,
            text_width,
            metrics.title_rows,
            metrics.title_size,
            ui.visuals().text_color(),
        ));
        let title_pos = rect.min + Vec2::new(metrics.text_gutter(), image_height + metrics.top_gap);
        let metadata_pos = title_pos + Vec2::new(0.0, title.size().y + metrics.title_metadata_gap);
        ui.painter()
            .galley(title_pos, title, ui.visuals().text_color());

        let color = ui.visuals().weak_text_color();
        let details = video_details(video, Utc::now());
        let suffix = ui.painter().layout_no_wrap(
            format!(" · {details}"),
            egui::FontId::proportional(metrics.metadata_size),
            color,
        );
        let channel_width = text_width - suffix.size().x;
        let ellipsis_width = ui
            .painter()
            .layout_no_wrap(
                "…".into(),
                egui::FontId::proportional(metrics.metadata_size),
                color,
            )
            .size()
            .x;
        let painter =
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(egui::Rect::from_min_max(
                    metadata_pos,
                    egui::pos2(rect.right(), rect.bottom()),
                )));
        if !video.channel_title.is_empty() && channel_width >= ellipsis_width {
            let channel = painter.layout_job(card_text_job(
                &video.channel_title,
                channel_width,
                metrics.metadata_rows,
                metrics.metadata_size,
                color,
            ));
            let suffix_pos = metadata_pos + Vec2::new(channel.size().x, 0.0);
            painter.galley(metadata_pos, channel, color);
            painter.galley(suffix_pos, suffix, color);
        } else {
            let details = painter.layout_job(card_text_job(
                &details,
                text_width,
                metrics.metadata_rows,
                metrics.metadata_size,
                color,
            ));
            painter.galley(metadata_pos, details, color);
        }
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::super::{
        ActiveJob, Event, FeedOwnerHandle, FeedlessApp, LogoutOutcome, Screen, HEADER_HEIGHT,
    };
    use super::{
        alert, brand, card_text_job, grid_layout, primary_button, profile_menu_button,
        secondary_button, video_card, ProfileMenuAction, VideoCardMetrics, CARD_GAP,
        FEED_HEADING_GAP, FEED_PADDING, TITLE_CARD_GAP, VIDEO_CARD_METRICS,
    };
    use crate::auth::OAuthClient;
    use crate::images;
    use crate::model::{initials, video_details, Profile, Subscription, Video, WatchProgress};
    use crate::rss;
    use crate::storage::{load_preferences, load_state, preferences_path, save_json, Preferences};
    use crate::theme::{configure_ui, Theme};
    use chrono::{DateTime, Utc};
    use eframe::egui::{self, Color32, Stroke, Vec2};
    use std::{
        collections::{HashMap, HashSet},
        fs,
        path::PathBuf,
        sync::atomic::Ordering,
        sync::mpsc,
    };

    const VIOLET: Color32 = Color32::from_rgb(180, 78, 255);

    struct CardRecord {
        video_id: String,
        id: egui::Id,
        rect: egui::Rect,
        visible: bool,
        clicked: bool,
    }

    #[derive(Default)]
    struct FeedFrame {
        cards: Vec<CardRecord>,
        progress_bars: Vec<(String, egui::Rect, f32, egui::Rounding)>,
        show_all_button: Option<egui::Rect>,
        rows: std::ops::Range<usize>,
        columns: usize,
        width: f32,
        prefix: f32,
        available: Option<egui::Rect>,
        inner_width: f32,
        scrollbar: Option<egui::Rect>,
        grid_id: Option<egui::Id>,
        scroll: Option<(egui::Id, f32, Vec2, egui::Rect)>,
    }

    #[derive(Clone, Copy, Debug)]
    struct ResponseRecord {
        id: egui::Id,
        rect: egui::Rect,
        clip: egui::Rect,
        enabled: bool,
    }

    #[derive(Clone, Copy, Debug)]
    struct SettingsScrollRecord {
        id: egui::Id,
        offset: Vec2,
        content_size: Vec2,
        inner: egui::Rect,
        bar: ResponseRecord,
        restored_scroll: egui::style::ScrollStyle,
    }

    #[derive(Default)]
    struct SettingsFrame {
        close: Option<ResponseRecord>,
        #[cfg(windows)]
        cookie_refresh: Option<ResponseRecord>,
        channels: HashMap<String, ResponseRecord>,
        themes: HashMap<Theme, ResponseRecord>,
        discord_toggle: Option<ResponseRecord>,
        scrolls: HashMap<bool, SettingsScrollRecord>,
        #[cfg(not(windows))]
        final_input: Option<ResponseRecord>,
    }

    thread_local! {
        static FEED_FRAME: std::cell::RefCell<Option<FeedFrame>> = const { std::cell::RefCell::new(None) };
        static SETTINGS_FRAME: std::cell::RefCell<SettingsFrame> = std::cell::RefCell::new(SettingsFrame::default());
    }

    pub(super) fn reset_settings_records() {
        SETTINGS_FRAME.with_borrow_mut(|frame| *frame = SettingsFrame::default());
    }

    #[cfg(windows)]
    pub(super) fn record_cookie_refresh(response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.cookie_refresh = Some(ResponseRecord {
                id: response.id,
                rect: response.rect,
                clip,
                enabled: response.enabled(),
            });
        });
    }

    #[cfg(windows)]
    fn cookie_refresh_record() -> ResponseRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.cookie_refresh.expect("cookie refresh response"))
    }

    pub(super) fn record_close(response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.close = Some(ResponseRecord {
                id: response.id,
                rect: response.rect,
                clip,
                enabled: response.enabled(),
            });
        });
    }

    #[cfg(not(windows))]
    pub(super) fn record_settings_input(response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.final_input = Some(ResponseRecord {
                id: response.id,
                rect: response.interact_rect,
                clip,
                enabled: response.enabled(),
            });
        });
    }

    pub(super) fn record_settings_scroll(
        selected: bool,
        scroll: &egui::scroll_area::ScrollAreaOutput<()>,
        ui: &egui::Ui,
    ) {
        let bar = ui
            .ctx()
            .read_response(scroll.id.with(1))
            .expect("channel scrollbar");
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.scrolls.insert(
                selected,
                SettingsScrollRecord {
                    id: scroll.id,
                    offset: scroll.state.offset,
                    content_size: scroll.content_size,
                    inner: scroll.inner_rect,
                    bar: ResponseRecord {
                        id: bar.id,
                        rect: bar.rect,
                        clip: ui.clip_rect(),
                        enabled: bar.enabled(),
                    },
                    restored_scroll: ui.spacing().scroll,
                },
            );
        });
    }

    fn settings_scroll(selected: bool) -> SettingsScrollRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.scrolls[&selected])
    }

    fn settings_close() -> ResponseRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.close.expect("settings close response"))
    }

    pub(super) fn record_channel(channel_id: &str, response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.channels.insert(
                channel_id.to_owned(),
                ResponseRecord {
                    id: response.id,
                    rect: response.rect,
                    clip,
                    enabled: response.enabled(),
                },
            );
        });
    }

    pub(super) fn record_theme(theme: Theme, response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.themes.insert(
                theme,
                ResponseRecord {
                    id: response.id,
                    rect: response.rect,
                    clip,
                    enabled: response.enabled(),
                },
            );
        });
    }

    fn settings_channel(channel_id: &str) -> ResponseRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.channels[channel_id])
    }

    fn settings_theme(theme: Theme) -> ResponseRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.themes[&theme])
    }

    pub(super) fn record_discord_toggle(response: &egui::Response, clip: egui::Rect) {
        SETTINGS_FRAME.with_borrow_mut(|frame| {
            frame.discord_toggle = Some(ResponseRecord {
                id: response.id,
                rect: response.rect,
                clip,
                enabled: response.enabled(),
            });
        });
    }

    fn settings_discord_toggle() -> ResponseRecord {
        SETTINGS_FRAME.with_borrow(|frame| frame.discord_toggle.expect("discord toggle response"))
    }

    pub(super) fn record_card(video: &Video, response: &egui::Response, clip: egui::Rect) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.cards.push(CardRecord {
                    video_id: video.video_id.clone(),
                    id: response.id,
                    rect: response.rect,
                    visible: clip.intersects(response.rect),
                    clicked: response.clicked(),
                });
            }
        });
    }

    pub(super) fn record_show_all_button(rect: egui::Rect) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.show_all_button = Some(rect);
            }
        });
    }

    pub(super) fn record_progress_bar(
        video: &Video,
        rect: egui::Rect,
        fraction: f32,
        rounding: egui::Rounding,
    ) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame
                    .progress_bars
                    .push((video.video_id.clone(), rect, fraction, rounding));
            }
        });
    }

    pub(super) fn record_rows(
        ui: &egui::Ui,
        rows: std::ops::Range<usize>,
        columns: usize,
        width: f32,
        prefix: f32,
    ) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.rows = rows;
                frame.columns = columns;
                frame.width = width;
                frame.prefix = prefix;
                frame.inner_width = ui.available_width();
                frame.grid_id = Some(ui.make_persistent_id("video_grid"));
            }
        });
    }

    pub(super) fn record_scroll(
        ctx: &egui::Context,
        scroll: &egui::scroll_area::ScrollAreaOutput<()>,
    ) {
        FEED_FRAME.with_borrow_mut(|frame| {
            if let Some(frame) = frame {
                frame.scrollbar = ctx
                    .read_response(scroll.id.with(1))
                    .map(|response| response.rect);
                frame.scroll = Some((
                    scroll.id,
                    scroll.state.offset.y,
                    scroll.content_size,
                    scroll.inner_rect,
                ));
            }
        });
    }

    fn synthetic_path(name: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "feedless-yt-{name}-{}-{timestamp}.json",
            std::process::id()
        ))
    }

    fn synthetic_video(title: &str) -> Video {
        Video {
            video_id: "Abc_-012345".into(),
            channel_id: "channel-a".into(),
            title: title.into(),
            channel_title: "Example channel".into(),
            published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        }
    }

    fn settings_app(ctx: &egui::Context, count: usize) -> FeedlessApp {
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            subscriptions: (0..count)
                .map(|index| Subscription {
                    channel_id: format!("channel-{index}"),
                    title: format!("Channel {index}"),
                    description: "description must not be drawn".into(),
                    thumbnail_url: None,
                })
                .collect(),
            selected_channels: (0..count)
                .filter(|index| index % 2 == 0)
                .map(|index| format!("channel-{index}"))
                .collect(),
            ..Default::default()
        };
        #[cfg(windows)]
        {
            app.cookie_checker = Some(|_| Err(crate::cookie_bridge::Failure::Disconnected));
            app.preferences.cookie_setup_completed = true;
        }
        app.open_settings(ctx);
        app
    }

    fn apply_theme(ctx: &egui::Context) {
        configure_ui(ctx);
        crate::theme::apply_theme(ctx, Theme::default());
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
    }

    /// post-setup fixture: the first-run cookie modal would otherwise
    /// (correctly) disable the header/page these tests drive directly.
    fn completed_setup(app: &mut FeedlessApp) {
        app.preferences.cookie_setup_completed = true;
    }

    fn scrolling_app(count: usize) -> FeedlessApp {
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            selected_channels: HashSet::from(["channel-a".into()]),
            videos: (0..count)
                .map(|index| {
                    let mut video = synthetic_video(&format!("video {index}"));
                    // deliberately invalid IDs keep click tests away from every playback backend.
                    video.video_id = format!("test-{index}");
                    video
                })
                .collect(),
            ..Default::default()
        };
        completed_setup(&mut app);
        app
    }

    fn feed_frame(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        offset: Option<f32>,
        events: Vec<egui::Event>,
    ) -> FeedFrame {
        let mut constructions = 0;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                app.header(ctx);
                let frame =
                    egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
                egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                    if let Some(offset) = offset {
                        let id = ui
                            .make_persistent_id(egui::Id::new("feed"))
                            .with(egui::Id::new("scroll_area"));
                        let mut state = egui::scroll_area::State::load(ctx, id).unwrap_or_default();
                        state.offset.y = offset;
                        state.store(ctx, id);
                    }
                    FEED_FRAME.with_borrow_mut(|frame| {
                        frame.as_mut().unwrap().available = Some(ui.available_rect_before_wrap());
                    });
                    let spacing = ui.spacing().item_spacing;
                    let scroll_style = ui.spacing().scroll;
                    app.feed_view(ui, ctx);
                    assert_eq!(ui.spacing().item_spacing, spacing);
                    assert_eq!(ui.spacing().scroll, scroll_style);
                });
                FEED_FRAME.with_borrow(|frame| {
                    constructions += frame.as_ref().unwrap().cards.len();
                });
            },
        );
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        // include discarded sizing passes in the construction budget.
        let visible_rows =
            (size.y / (VIDEO_CARD_METRICS.height(ctx, frame.width) + CARD_GAP)).ceil() as usize;
        assert!(
            constructions <= (visible_rows + 2) * frame.columns.max(1) * 2,
            "constructions {constructions} visible_rows {visible_rows} columns {} width {} cards {}",
            frame.columns,
            frame.width,
            frame.cards.len()
        );
        frame
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.1, "{actual} != {expected}");
    }

    fn hover_frame<R>(
        ctx: &egui::Context,
        enabled: bool,
        events: Vec<egui::Event>,
        mut content: impl FnMut(&mut egui::Ui) -> R,
    ) -> (egui::FullOutput, R) {
        let mut result = None;
        let mut input = header_input(760.0, events);
        input.time = Some(ctx.input(|input| input.time) + 1.0 / 60.0);
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                result = Some(content(ui));
            });
        });
        (output, result.unwrap())
    }

    #[test]
    fn custom_hover_paints_enter_leave_reversal_and_immediate_focus_without_moving() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.18);
        let frame =
            |enabled, events| hover_frame(&ctx, enabled, events, super::settings_close_button);
        let (idle, response) = frame(true, vec![]);
        let fill = |output: &egui::FullOutput| {
            settings_rect_shapes(output)
                .into_iter()
                .find(|shape| shape.rect == response.rect && shape.fill != Color32::TRANSPARENT)
                .map_or(0, |shape| shape.fill.a())
        };
        assert_eq!(fill(&idle), 0);
        let enter = vec![egui::Event::PointerMoved(response.rect.center())];
        let mut middle = 0;
        for _ in 0..4 {
            let (output, current) = frame(true, enter.clone());
            assert_eq!((current.id, current.rect), (response.id, response.rect));
            let alpha = fill(&output);
            assert!(alpha > middle && alpha < 255);
            middle = alpha;
        }
        let leave_event = vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))];
        let (leave, _) = frame(true, leave_event.clone());
        assert!(fill(&leave) > 0 && fill(&leave) < middle);
        let (reversed, _) = frame(true, enter.clone());
        assert!((i16::from(fill(&reversed)) - i16::from(middle)).abs() <= 1);
        for _ in 0..12 {
            let _ = frame(true, enter.clone());
        }
        let (settled, _) = frame(true, vec![]);
        assert_eq!(fill(&settled), 255);
        for _ in 0..12 {
            let _ = frame(true, leave_event.clone());
        }
        let (idle, _) = frame(true, vec![]);
        assert_eq!(fill(&idle), 0);
        ctx.memory_mut(|memory| memory.request_focus(response.id));
        let (focused, focused_response) = frame(true, vec![]);
        assert!(focused_response.has_focus());
        assert!(settings_rect_shapes(&focused).iter().any(|shape| {
            shape.rect == response.rect
                && shape.stroke == Stroke::new(1.0_f32, ctx.style().visuals.hyperlink_color)
        }));
        let (disabled, disabled_response) = frame(false, enter);
        assert!(!disabled_response.hovered());
        assert_eq!(fill(&disabled), 0);
        let (clipped, _) = hover_frame(&ctx, true, vec![], |ui| {
            ui.set_clip_rect(egui::Rect::NOTHING);
            super::settings_close_button(ui)
        });
        assert!(settings_rect_shapes(&clipped)
            .iter()
            .all(|shape| shape.rect != response.rect));
    }

    #[test]
    fn native_hover_interpolates_paint_and_preserves_immediate_press_focus_and_disabled_state() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.18);
        let frame = |enabled, events| {
            hover_frame(&ctx, enabled, events, |ui| {
                let widgets = ui.visuals().widgets.clone();
                let response = super::animated_button(ui, egui::Button::new("Native hover"));
                assert_eq!(ui.visuals().widgets, widgets);
                response
            })
        };
        let (idle, response) = frame(true, vec![]);
        let fill = |output: &egui::FullOutput| {
            settings_rect_shapes(output)
                .into_iter()
                .find(|shape| {
                    shape.rect.contains(response.rect.center()) && shape.rect.height() < 100.0
                })
                .expect("native button frame")
                .fill
        };
        let enter = vec![egui::Event::PointerMoved(response.rect.center())];
        let mut middle = fill(&idle);
        for _ in 0..4 {
            let (output, current) = frame(true, enter.clone());
            assert_eq!((current.id, current.rect), (response.id, response.rect));
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::PointingHand
            );
            middle = fill(&output);
        }
        let widgets = &ctx.style().visuals.widgets;
        assert_ne!(middle, widgets.inactive.weak_bg_fill);
        assert_ne!(middle, widgets.hovered.weak_bg_fill);
        for _ in 0..12 {
            let _ = frame(true, enter.clone());
        }
        let (settled, _) = frame(true, vec![]);
        assert_eq!(fill(&settled), widgets.hovered.weak_bg_fill);
        let leave_event = vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))];
        let mut leaving = fill(&settled);
        for _ in 0..3 {
            leaving = fill(&frame(true, leave_event.clone()).0);
        }
        assert_ne!(leaving, fill(&settled));
        assert_ne!(leaving, fill(&idle));
        let (pressed, pressed_response) = frame(
            true,
            vec![
                egui::Event::PointerMoved(response.rect.center()),
                egui::Event::PointerButton {
                    pos: response.rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(pressed_response.is_pointer_button_down_on());
        assert_eq!(fill(&pressed), widgets.active.weak_bg_fill);
        let _ = frame(
            true,
            vec![egui::Event::PointerButton {
                pos: response.rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        ctx.memory_mut(|memory| memory.request_focus(response.id));
        let (focused, focused_response) = frame(true, vec![egui::Event::PointerGone]);
        assert!(focused_response.has_focus());
        assert_eq!(fill(&focused), widgets.active.weak_bg_fill);
        let (disabled, disabled_response) = frame(false, enter.clone());
        let (disabled_idle, _) = frame(false, vec![egui::Event::PointerGone]);
        assert!(!disabled_response.enabled() && !disabled_response.hovered());
        assert_eq!(
            disabled.platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
        assert_eq!(fill(&disabled), fill(&disabled_idle));
    }

    #[test]
    fn scroll_hover_softens_solid_and_floating_paint_and_restores_nested_content_styles() {
        for floating in [false, true] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            ctx.style_mut(|style| style.animation_time = 0.18);
            let frame = |events| {
                hover_frame(&ctx, true, events, |ui| {
                    ui.spacing_mut().scroll = if floating {
                        egui::style::ScrollStyle::floating()
                    } else {
                        egui::style::ScrollStyle::solid()
                    };
                    let style = ui.style().clone();
                    let scroll = super::with_scroll_hover(
                        ui,
                        egui::Id::new("hover_scroll"),
                        |ui, original| {
                            egui::ScrollArea::vertical()
                                .id_salt("hover_scroll")
                                .auto_shrink([false, false])
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    ui.set_style(original.clone());
                                    assert_eq!(ui.style(), &style);
                                    super::with_scroll_hover(
                                        ui,
                                        egui::Id::new("nested"),
                                        |ui, nested| {
                                            egui::ScrollArea::vertical()
                                                .id_salt("nested")
                                                .auto_shrink([false, false])
                                                .max_width(ui.available_width() - 24.0)
                                                .max_height(60.0)
                                                .show(ui, |ui| {
                                                    ui.set_style(nested.clone());
                                                    assert_eq!(ui.style(), &style);
                                                    ui.set_min_height(300.0);
                                                });
                                        },
                                    );
                                    assert_eq!(ui.style(), &style);
                                    ui.set_min_height(700.0);
                                })
                        },
                    );
                    assert_eq!(ui.style(), &style);
                    let response = ctx.read_response(scroll.id.with(1)).expect("scrollbar");
                    (response, scroll.inner_rect)
                })
            };
            for _ in 0..16 {
                let _ = frame(vec![]);
            }
            let (idle, (bar, inner)) = frame(vec![]);
            let handle = |output: &egui::FullOutput, bar: &egui::Response| {
                *settings_rect_shapes(output)
                    .into_iter()
                    .find(|shape| {
                        (shape.rect.right() - bar.rect.right()).abs() < 0.1
                            && (shape.rect.top() - bar.rect.top()).abs() < 0.1
                            && shape.rect.height() < bar.rect.height()
                    })
                    .expect("scrollbar handle")
            };
            let idle_color = handle(&idle, &bar).fill;
            let point = egui::pos2(bar.rect.right() - 1.0, bar.rect.top() + 10.0);
            let enter = vec![egui::Event::PointerMoved(point)];
            let mut middle = idle_color;
            for _ in 0..4 {
                let (output, (bar, current_inner)) = frame(enter.clone());
                assert_eq!(current_inner, inner);
                middle = handle(&output, &bar).fill;
            }
            for _ in 0..16 {
                let _ = frame(enter.clone());
            }
            let (settled, (bar, current_inner)) = frame(vec![]);
            let settled_color = handle(&settled, &bar).fill;
            assert_eq!(current_inner, inner);
            assert_ne!(middle, idle_color, "floating={floating}");
            assert_ne!(middle, settled_color, "floating={floating}");
            let mut leaving = settled_color;
            for _ in 0..3 {
                let (output, (bar, _)) =
                    frame(vec![egui::Event::PointerMoved(egui::pos2(700.0, 500.0))]);
                leaving = handle(&output, &bar).fill;
            }
            assert_ne!(leaving, settled_color);
            for _ in 0..16 {
                let _ = frame(vec![]);
            }
            let (idle_again, (bar, _)) = frame(vec![]);
            assert_eq!(handle(&idle_again, &bar).fill, idle_color);
            let (pressed, (bar, _)) = frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            assert!(bar.is_pointer_button_down_on());
            let active = ctx.style().visuals.widgets.active;
            assert_eq!(
                handle(&pressed, &bar).fill,
                if floating {
                    active.fg_stroke.color
                } else {
                    active.bg_fill
                }
            );
        }
    }

    fn header_logo_shape<'a>(
        output: &'a egui::FullOutput,
        app: &FeedlessApp,
    ) -> (&'a egui::epaint::Mesh, egui::Rect) {
        let texture_id = app.header_logo.as_ref().expect("header logo loaded").id();
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => {
                    Some((mesh, shape.clip_rect))
                }
                _ => None,
            })
            .expect("header logo painted")
    }

    fn header_input(width: f32, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(width, 760.0),
            )),
            events,
            ..Default::default()
        }
    }

    fn header_text<'a>(output: &'a egui::FullOutput, label: &str) -> &'a egui::epaint::TextShape {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text {label}"))
    }

    fn settings_frame_at(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        time: f64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| {
                app.settings_animation(ctx);
                let visibility = app.settings_visibility;
                if ctx.input(|input| input.key_pressed(egui::Key::F5))
                    && super::super::feed_shortcuts_enabled(app.screen, app.settings_visible())
                {
                    app.load_feed(ctx);
                }
                app.header(ctx);
                app.central_panel(ctx);
                app.settings_popup(ctx);
                assert_eq!(
                    app.settings_visibility, visibility,
                    "animation must tick once per pass"
                );
            },
        )
    }

    fn settings_frame(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        if app.settings_open
            && egui::containers::AreaState::load(ctx, egui::Id::new("settings_popup")).is_none()
        {
            // settle initial geometry and the settings fade before input; never replay events.
            let frames = 20;
            for _ in 0..frames {
                settings_frame_at(
                    ctx,
                    app,
                    size,
                    ctx.input(|input| input.time) + 1.0 / 60.0,
                    vec![],
                );
            }
        }
        settings_frame_at(
            ctx,
            app,
            size,
            ctx.input(|input| input.time) + 1.0 / 60.0,
            events,
        )
    }

    fn settings_content_rect(ctx: &egui::Context) -> egui::Rect {
        egui::containers::AreaState::load(ctx, egui::Id::new("settings_popup"))
            .expect("settings popup")
            .rect()
            .shrink2(
                super::settings_window_frame(&ctx.style())
                    .total_margin()
                    .sum()
                    * 0.5,
            )
    }

    fn settings_click(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        point: egui::Pos2,
    ) -> egui::FullOutput {
        settings_frame(
            ctx,
            app,
            ctx.screen_rect().size(),
            vec![egui::Event::PointerMoved(point)],
        );
        let mut output = None;
        for pressed in [true, false] {
            output = Some(settings_frame(
                ctx,
                app,
                ctx.screen_rect().size(),
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            ));
        }
        output.unwrap()
    }

    fn has_text(output: &egui::FullOutput, label: &str) -> bool {
        output.shapes.iter().any(|shape| {
            matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.job.text == label
            )
        })
    }

    fn key_press(key: egui::Key) -> Vec<egui::Event> {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec()
    }

    #[test]
    fn empty_watch_history_hides_section_and_progress_bars_use_saved_fraction() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(3);
        let size = Vec2::new(760.0, 624.0);
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Watch history"));
        let feed = header_text(&output, "For you");
        assert_near(feed.pos.y, HEADER_HEIGHT + FEED_PADDING);
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(frame.progress_bars.is_empty());
        // seed progress for the first card and a history entry.
        let mut video = app.videos[0].clone();
        video.video_id = "Abc_-012345".into();
        video.duration = Some(100);
        app.videos[0] = video.clone();
        app.watch_history = vec![video.clone()];
        app.watch_progress.insert(
            video.video_id.clone(),
            WatchProgress {
                video_id: video.video_id.clone(),
                position_seconds: 25,
                duration_seconds: Some(100),
            },
        );
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Watch history"));
        assert!(!has_text(&output, "Show all"));
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        let bar = frame
            .progress_bars
            .iter()
            .find(|(id, _, _, _)| id == &video.video_id)
            .expect("progress bar");
        assert_near(bar.2, 0.25);
        // partial bar: soft bottom-left only (interior right end stays square).
        assert_eq!(
            bar.3,
            egui::Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 8.0,
                se: 0.0,
            }
        );
        // moved, not duplicated: exactly one card, in the shelf row.
        assert_eq!(
            frame
                .cards
                .iter()
                .filter(|c| c.video_id == video.video_id)
                .count(),
            1
        );
        let card = frame
            .cards
            .iter()
            .find(|c| c.video_id == video.video_id)
            .unwrap();
        let history = header_text(&output, "Watch history");
        let feed = header_text(&output, "For you");
        assert!(card.rect.top() > history.pos.y + history.galley.size().y);
        assert!(card.rect.bottom() <= feed.pos.y + 0.1);
        assert_near(bar.1.left(), card.rect.left());
        assert_near(bar.1.width(), card.rect.width() * 0.25);
        // full bar reaches the right edge: both bottom corners are soft.
        app.watch_progress
            .get_mut(&video.video_id)
            .unwrap()
            .position_seconds = 100;
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let _ = settings_frame(&ctx, &mut app, size, vec![]);
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        let full = frame
            .progress_bars
            .iter()
            .find(|(id, _, _, _)| id == &video.video_id)
            .expect("full progress bar");
        assert_near(full.2, 1.0);
        assert_eq!((full.3.sw, full.3.se), (8.0, 8.0));
    }

    #[test]
    fn watch_history_overflow_button_opens_full_page_and_brand_returns() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(3);
        let size = Vec2::new(760.0, 624.0);
        app.watch_history = (0..5)
            .map(|index| {
                let mut video = synthetic_video(&format!("watched {index}"));
                video.video_id = format!("hist{index:07}");
                video
            })
            .collect();
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Show all"));
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        let button = frame.show_all_button.expect("show-all button");
        let shelf_history = frame
            .cards
            .iter()
            .filter(|card| card.video_id.starts_with("hist"))
            .count();
        assert_eq!(shelf_history, frame.columns.saturating_sub(1));
        // thumbnail-height, level with the shelf thumbnails.
        assert_near(
            button.height(),
            VIDEO_CARD_METRICS.image_height(frame.width),
        );
        if let Some(card) = frame
            .cards
            .iter()
            .find(|card| card.video_id.starts_with("hist"))
        {
            assert_near(button.top(), card.rect.top());
        }
        // click the button: the full-page history replaces the feed.
        let point = button.center();
        for pressed in [true, false] {
            let _ = feed_frame(
                &ctx,
                &mut app,
                size,
                Some(0.0),
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.watch_history_open);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Watch history"));
        assert!(!has_text(&output, "For you"));
        assert!(!has_text(&output, "Show all"));
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(frame.show_all_button.is_none());
        for index in 0..5 {
            assert!(
                frame
                    .cards
                    .iter()
                    .any(|card| card.video_id == format!("hist{index:07}")),
                "history page missing card {index}"
            );
        }
        // the header brand returns from the history page to the feed.
        let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let (mesh, _) = header_logo_shape(&output, &app);
        let point = mesh.calc_bounds().center();
        for events in [
            vec![egui::Event::PointerMoved(point)],
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        ] {
            let _ = ctx.run(header_input(760.0, events), |ctx| app.header(ctx));
        }
        assert!(!app.watch_history_open);
    }

    #[test]
    fn feed_sections_reserve_an_empty_card_row_above_for_you() {
        for size in [Vec2::new(760.0, 624.0), Vec2::new(300.0, 760.0)] {
            for (count, selected, loading) in [
                (3, true, false),
                (0, true, false),
                (0, true, true),
                (0, false, false),
            ] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                let mut app = scrolling_app(count);
                app.watch_history = vec![synthetic_video("history")];
                if !selected {
                    app.selected_channels.clear();
                }
                if loading {
                    app.active_job = Some(ActiveJob::Feed);
                }
                feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
                let (_, _, _, viewport) = frame.scroll.unwrap();
                let history = header_text(&output, "Watch history");
                let feed = header_text(&output, "For you");
                let (_, width) = grid_layout(viewport.width() - FEED_PADDING * 2.0);
                assert_near(history.pos.x, viewport.left() + FEED_PADDING);
                assert_near(history.pos.y, viewport.top() + FEED_PADDING);
                assert_near(feed.pos.x, history.pos.x);
                for heading in [history, feed] {
                    assert_eq!(
                        heading.galley.job.sections[0].format.font_id,
                        egui::FontId::new(22.0, egui::FontFamily::Name("Signika".into()))
                    );
                }
                assert_near(
                    feed.pos.y - history.pos.y - history.galley.size().y,
                    VIDEO_CARD_METRICS.height(&ctx, width) + CARD_GAP * 2.0,
                );
                if let Some(first) = frame
                    .cards
                    .iter()
                    .find(|card| card.video_id.starts_with("test-"))
                {
                    assert_near(
                        first.rect.top() - feed.pos.y - feed.galley.size().y,
                        FEED_HEADING_GAP,
                    );
                }
                if count > 0 {
                    let short = Vec2::new(380.0, 312.0);
                    let bottom = feed_frame(&ctx, &mut app, short, Some(f32::MAX), vec![]);
                    assert!(bottom.cards.iter().any(|card| card.visible));
                } else if selected && !loading {
                    // the history shelf itself is the content; no empty-feed message.
                    assert!(!has_text(&output, "No videos found yet."));
                } else {
                    let message = if !selected {
                        "Choose channels to shape your feed."
                    } else {
                        "Loading your selected channels…"
                    };
                    assert!(has_text(&output, message));
                }
            }
        }
    }

    #[test]
    fn feed_width_tracks_the_monitor_without_changing_height_or_identity() {
        for (zoom, native_scale) in [(1.0, 1.0), (1.25, 2.0)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            ctx.set_zoom_factor(zoom);
            let _ = ctx.run(egui::RawInput::default(), |_| {});
            let mut app = scrolling_app(1000);
            let mut identity = None;
            for (window_width, monitor_width, expected_width) in [
                (760.0, Some(1600.0), 760.0),
                (1400.0, Some(1600.0), 1280.0),
                (1400.0, Some(1200.0), 960.0),
                (1400.0, None, 1400.0),
                (1400.0, Some(1600.0), 1280.0),
            ] {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(window_width, 1000.0),
                    )),
                    ..Default::default()
                };
                let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
                viewport.monitor_size = monitor_width.map(|width| Vec2::new(width, 1200.0));
                viewport.native_pixels_per_point = Some(native_scale);
                let _ = ctx.run(input, |ctx| {
                    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                    app.header(ctx);
                    let frame =
                        egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
                    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                        FEED_FRAME.with_borrow_mut(|frame| {
                            frame.as_mut().unwrap().available =
                                Some(ui.available_rect_before_wrap());
                        });
                        app.feed_view(ui, ctx);
                    });
                });
                let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
                let available = frame.available.unwrap();
                let (scroll_id, offset, _, inner) = frame.scroll.unwrap();
                let scrollbar = frame.scrollbar.unwrap();
                let scroll_style = egui::style::ScrollStyle::solid();
                assert_near(ctx.pixels_per_point(), zoom * native_scale);
                assert_near(
                    inner.width() + scroll_style.allocated_width(),
                    available.width(),
                );
                assert_near(scrollbar.right(), window_width);
                assert_near(
                    frame.inner_width + 2.0 * FEED_PADDING + scroll_style.allocated_width(),
                    expected_width,
                );
                assert_near(inner.top(), available.top());
                assert_near(inner.bottom(), available.bottom());
                assert_near(offset, 0.0);
                assert_near(scrollbar.width(), scroll_style.bar_width);
                let first = &frame.cards[0];
                assert_near(
                    first.rect.left(),
                    (window_width - expected_width) / 2.0 + FEED_PADDING,
                );
                let last_column_right = first.rect.left() + frame.inner_width;
                assert_near(
                    window_width - last_column_right,
                    (window_width - expected_width) / 2.0
                        + FEED_PADDING
                        + scroll_style.allocated_width(),
                );
                let ids = (scroll_id, frame.grid_id, first.id);
                assert_eq!(*identity.get_or_insert(ids), ids);
                assert_eq!(first.video_id, "test-0");
                assert!(frame.cards.iter().any(|card| card.visible));
                for card in &frame.cards {
                    assert_near(card.rect.width(), frame.width);
                    assert_near(
                        card.rect.height() - VIDEO_CARD_METRICS.body_height(&ctx),
                        card.rect.width() * 9.0 / 16.0,
                    );
                    assert!(
                        card.rect.right() <= scrollbar.left() - scroll_style.bar_inner_margin + 0.1
                    );
                }
            }
        }
    }

    #[test]
    fn virtual_feed_geometry_and_actual_card_constructions() {
        for count in [1, 2, 3, 100, 1000, 101] {
            for (columns, screen_width) in [
                (1, 300.0),
                (1, 595.0),
                (2, 596.0),
                (2, 597.0),
                (2, 600.0),
                (3, 900.0),
                (4, 1200.0),
            ] {
                let size = Vec2::new(screen_width, 760.0);
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                let mut app = scrolling_app(count);
                let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
                let (_, _, extent, viewport) = top.scroll.unwrap();
                assert_eq!(top.columns, columns);
                let pitch = VIDEO_CARD_METRICS.height(&ctx, top.width) + CARD_GAP;
                let max_offset = (extent.y - viewport.height()).max(0.0);
                // include row transitions and the scroll area's clipping margin.
                for offset in [
                    0.0,
                    top.prefix - 0.5,
                    top.prefix,
                    top.prefix + pitch - 0.5,
                    top.prefix + pitch,
                    top.prefix + pitch + 0.5,
                    max_offset / 2.0,
                    max_offset,
                ] {
                    let offset = offset.min(max_offset);
                    let frame = feed_frame(&ctx, &mut app, size, Some(offset), vec![]);
                    let (scroll_id, actual_offset, extent, viewport) = frame.scroll.unwrap();
                    assert_eq!(scroll_id, top.scroll.unwrap().0);
                    assert_eq!(frame.grid_id, top.grid_id);
                    assert_near(actual_offset, offset);
                    let scroll_style = egui::style::ScrollStyle::solid();
                    let available = frame.available.unwrap();
                    assert_near(
                        frame.inner_width,
                        (available.width() - scroll_style.allocated_width() - 2.0 * FEED_PADDING)
                            .max(0.0),
                    );
                    let (actual_columns, actual_width) = grid_layout(frame.inner_width);
                    assert_eq!(columns, actual_columns);
                    assert_near(frame.width, actual_width);
                    let scrollbar = frame.scrollbar.expect("reserved scrollbar");
                    assert_near(scrollbar.width(), scroll_style.bar_width);
                    assert_near(scrollbar.right(), available.right());
                    for card in &frame.cards {
                        assert!(
                            card.rect.right()
                                <= scrollbar.left() - scroll_style.bar_inner_margin + 0.1
                        );
                        assert!(!card.rect.intersects(scrollbar));
                    }
                    let used_columns = columns.min(count);
                    let used_width =
                        used_columns as f32 * frame.width + CARD_GAP * (used_columns - 1) as f32;
                    assert!(extent.x >= FEED_PADDING + used_width - 0.1);
                    assert!(extent.x <= viewport.width() + 0.1);
                    assert_near(
                        viewport.width() - 2.0 * FEED_PADDING,
                        columns as f32 * frame.width + CARD_GAP * (columns - 1) as f32,
                    );
                    assert_near(
                        extent.y,
                        frame.prefix + count.div_ceil(columns) as f32 * pitch - CARD_GAP
                            + FEED_PADDING,
                    );
                    let clip_margin = ctx.style().visuals.clip_rect_margin;
                    let first =
                        ((offset - clip_margin - frame.prefix).max(0.0) / pitch).floor() as usize;
                    let last = ((offset + viewport.height() + clip_margin - frame.prefix).max(0.0)
                        / pitch)
                        .ceil() as usize
                        + 1;
                    let rows = count.div_ceil(columns);
                    let first = if last > rows {
                        rows.saturating_sub(last - first)
                    } else {
                        first
                    };
                    let last = last.min(rows);
                    assert_eq!(frame.rows, first..last);
                    assert_eq!(
                        frame.cards.len(),
                        (last * columns).min(count) - first * columns
                    );
                    assert!(
                        frame.cards.len() < 24,
                        "constructed {} of {count}",
                        frame.cards.len()
                    );
                    let clip = viewport.expand(ctx.style().visuals.clip_rect_margin);
                    for index in 0..count {
                        let rect = egui::Rect::from_min_size(
                            viewport.min
                                + Vec2::new(
                                    FEED_PADDING
                                        + (index % columns) as f32 * (frame.width + CARD_GAP),
                                    frame.prefix + (index / columns) as f32 * pitch - offset,
                                ),
                            Vec2::new(frame.width, VIDEO_CARD_METRICS.height(&ctx, frame.width)),
                        );
                        let constructed = (first * columns..last * columns).contains(&index);
                        assert!(
                            !clip.intersects(rect) || constructed,
                            "visible card {index} skipped"
                        );
                        if constructed {
                            let card = &frame.cards[index - first * columns];
                            assert_eq!(card.video_id, format!("test-{index}"));
                            assert_near(card.rect.min.distance(rect.min), 0.0);
                            assert_near(card.rect.max.distance(rect.max), 0.0);
                        }
                    }
                    if offset == max_offset {
                        if max_offset > 0.0 {
                            assert_near(
                                viewport.bottom() - frame.cards.last().unwrap().rect.bottom(),
                                FEED_PADDING,
                            );
                        }
                        assert_eq!(
                            frame.cards.last().unwrap().video_id,
                            format!("test-{}", count - 1)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn virtual_feed_scrollbar_click_and_drag_update_cards_without_activation() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.spacing.scroll = egui::style::ScrollStyle::thin());
        let original_scroll_style = ctx.style().spacing.scroll;
        let mut app = scrolling_app(100);
        let size = Vec2::new(564.0, 760.0);
        let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let scrollbar = top.scrollbar.unwrap();
        let pos = scrollbar.center();
        feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![egui::Event::PointerMoved(pos)],
        );
        let pressed = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(pressed.scroll.unwrap().1 > top.scroll.unwrap().1);
        let after_click = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert_near(after_click.scroll.unwrap().1, pressed.scroll.unwrap().1);
        assert!(after_click.rows.start > top.rows.start);
        assert_ne!(after_click.cards[0].video_id, top.cards[0].video_id);
        assert!(after_click.cards.iter().any(|card| card.visible));

        let pos = egui::pos2(
            scrollbar.center().x,
            scrollbar.bottom() - scrollbar.height() / 4.0,
        );
        let dragged = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![egui::Event::PointerMoved(pos)],
        );
        assert!(dragged.scroll.unwrap().1 > after_click.scroll.unwrap().1);
        let after_drag = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert_near(after_drag.scroll.unwrap().1, dragged.scroll.unwrap().1);
        assert!(after_drag.rows.start > after_click.rows.start);
        assert_ne!(after_drag.cards[0].video_id, after_click.cards[0].video_id);
        assert!(after_drag.cards.iter().any(|card| card.visible));
        let released = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        for frame in [&pressed, &after_click, &dragged, &after_drag, &released] {
            assert!(frame.cards.iter().all(|card| !card.clicked));
        }
        assert!(app.playing.is_none());
        assert!(app.error.is_none());
        assert_eq!(ctx.style().spacing.scroll, original_scroll_style);
    }

    #[test]
    fn virtual_feed_clamps_after_resize_and_shrink_without_a_blank_frame() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let narrow = Vec2::new(300.0, 760.0);
        let top = feed_frame(&ctx, &mut app, narrow, Some(0.0), vec![]);
        let (_, _, extent, viewport) = top.scroll.unwrap();
        let bottom = extent.y - viewport.height();
        feed_frame(&ctx, &mut app, narrow, Some(bottom), vec![]);
        for (size, count) in [
            (Vec2::new(1200.0, 760.0), 1000),
            (Vec2::new(1200.0, 760.0), 7),
            (narrow, 1),
        ] {
            app.videos.truncate(count);
            let frame = feed_frame(&ctx, &mut app, size, None, vec![]);
            let (_, offset, extent, viewport) = frame.scroll.unwrap();
            assert_near(offset, (extent.y - viewport.height()).max(0.0));
            assert!(frame.cards.iter().any(|card| card.visible));
            let pitch = VIDEO_CARD_METRICS.height(&ctx, frame.width) + CARD_GAP;
            for (index, card) in frame.cards.iter().enumerate() {
                assert_near(
                    card.rect.top(),
                    viewport.top()
                        + frame.prefix
                        + (frame.rows.start + index / frame.columns) as f32 * pitch
                        - offset,
                );
            }
            assert_eq!(
                frame.cards.last().unwrap().video_id,
                format!("test-{}", count - 1)
            );
            let next = feed_frame(&ctx, &mut app, size, None, vec![]);
            assert_near(next.scroll.unwrap().1, offset);
        }
    }

    #[test]
    fn clearing_a_scrolled_feed_reveals_the_empty_state_and_keeps_it_scrollable() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let size = Vec2::new(760.0, 624.0);
        feed_frame(&ctx, &mut app, size, Some(f32::MAX), vec![]);
        app.videos.clear();
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Watch history"));
        assert!(has_text(&output, "No videos found yet."));

        let short = Vec2::new(380.0, 312.0);
        let frame = feed_frame(&ctx, &mut app, short, Some(0.0), vec![]);
        let (_, _, extent, viewport) = frame.scroll.unwrap();
        let offset = (extent.y - viewport.height()).max(0.0);
        assert!(offset > 0.0);
        feed_frame(&ctx, &mut app, short, Some(offset), vec![]);
        let output = settings_frame(&ctx, &mut app, short, vec![]);
        assert!(has_text(&output, "No videos found yet."));
    }

    #[test]
    fn virtual_feed_preserves_video_ids_and_scrolled_click_target() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let size = Vec2::new(900.0, 760.0);
        feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let middle = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
        let moved = feed_frame(&ctx, &mut app, size, Some(3270.0), vec![]);
        let target = middle
            .cards
            .iter()
            .find(|card| {
                card.visible
                    && moved.cards.iter().any(|current| {
                        current.video_id == card.video_id
                            && moved.scroll.unwrap().3.contains(current.rect.center())
                    })
            })
            .unwrap();
        assert_near(moved.scroll.unwrap().1, 3270.0);
        assert_ne!(middle.rows.start, moved.rows.start);
        let same = moved
            .cards
            .iter()
            .find(|card| card.video_id == target.video_id)
            .unwrap();
        assert_eq!(same.id, target.id);
        assert_eq!(middle.grid_id, moved.grid_id);
        let pos = same.rect.center();
        let mut clicked = None;
        for pressed in [true, false] {
            let frame = feed_frame(
                &ctx,
                &mut app,
                size,
                None,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            if !pressed {
                clicked = frame.cards.into_iter().find(|card| card.clicked);
            }
        }
        let clicked = clicked.expect("scrolled card received the click");
        assert_eq!(clicked.video_id, target.video_id);
        assert_eq!(clicked.id, target.id);
        assert!(app
            .error
            .as_deref()
            .unwrap()
            .contains("Invalid YouTube video ID"));
        assert!(app.playing.is_none());
        assert_eq!(app.videos.len(), 1000);

        app.videos.rotate_left(3);
        let reordered = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
        let resized = feed_frame(
            &ctx,
            &mut app,
            Vec2::new(1200.0, 760.0),
            Some(2300.0),
            vec![],
        );
        for frame in [&reordered, &resized] {
            let same = frame
                .cards
                .iter()
                .find(|card| card.video_id == target.video_id)
                .unwrap();
            assert_eq!(same.id, target.id);
            assert_eq!(frame.grid_id, middle.grid_id);
        }
    }

    #[test]
    fn virtual_feed_responds_to_wheel_input_over_the_cards() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(1000);
        let size = Vec2::new(900.0, 760.0);
        let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let pos = top.scroll.unwrap().3.center();
        let scrolled = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -300.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(scrolled.scroll.unwrap().1 > 0.0);
        let next = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert!(next.cards.iter().any(|card| card.visible));
        assert!(next.cards[0].rect.top() < top.cards[0].rect.top());
    }

    #[test]
    fn grid_columns_fill_available_width_with_equal_cards() {
        for available in [240.0, 760.0, 1100.0, 1600.0] {
            let (columns, width) = grid_layout(available);
            assert!((1..=4).contains(&columns));
            assert!(
                (columns as f32 * width + CARD_GAP * (columns - 1) as f32 - available).abs()
                    < 0.001
            );
        }
    }

    #[test]
    fn bundled_fonts_are_installed_with_builtin_fallbacks() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp::default();
        let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let definitions = ctx.fonts(|fonts| {
            assert!(fonts.has_glyphs(&egui::FontId::proportional(15.0), "Settings · … ▶ →"));
            fonts.lock().fonts.definitions().clone()
        });
        let defaults = egui::FontDefinitions::default();
        let proportional = &definitions.families[&egui::FontFamily::Proportional];
        assert_eq!(proportional[0], "IBM Plex Sans");
        assert_eq!(
            &proportional[1..],
            defaults.families[&egui::FontFamily::Proportional]
        );
        let header = &definitions.families[&egui::FontFamily::Name("Signika".into())];
        assert_eq!(header[0], "Signika");
        assert_eq!(&header[1..], proportional);
        assert_eq!(
            definitions.families[&egui::FontFamily::Monospace],
            defaults.families[&egui::FontFamily::Monospace]
        );
        assert_eq!(
            definitions.font_data["IBM Plex Sans"].font.as_ref(),
            include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf")
        );
        assert_eq!(
            definitions.font_data["Signika"].font.as_ref(),
            include_bytes!("../../assets/fonts/Signika-Semibold.ttf")
        );
        let brand = header_text(&output, "Feedless");
        assert_eq!(
            brand.galley.job.sections[0].format.font_id,
            egui::FontId::new(24.0, egui::FontFamily::Name("Signika".into()))
        );
    }

    #[test]
    fn long_titles_and_channels_are_elided_in_fixed_rows() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let text = "a very long title or channel ".repeat(30);
            for rows in [1, 2] {
                let galley = ctx.fonts(|fonts| {
                    fonts.layout_job(card_text_job(&text, 212.0, rows, 15.0, Color32::WHITE))
                });
                assert_eq!(galley.rows.len(), rows);
                assert!(galley.elided);
                assert!(galley.rect.width() <= 212.01);
            }
        });
    }

    #[test]
    fn player_recommendations_take_latest_two_same_channel_and_ten_others() {
        let make = |id: &str, channel: &str, day: u32| {
            let mut video = synthetic_video(id);
            video.video_id = id.to_owned();
            video.channel_id = channel.to_owned();
            video.published_at =
                DateTime::parse_from_rfc3339(&format!("2024-01-{day:02}T00:00:00Z"))
                    .unwrap()
                    .with_timezone(&Utc);
            video
        };
        let current = make("current", "channel-a", 28);
        // deliberately shuffled: selection must follow published_at, not order.
        let mut videos = vec![
            make("a-old", "channel-a", 1),
            make("a-new", "channel-a", 27),
            make("a-mid", "channel-a", 15),
            current.clone(),
        ];
        for day in [3, 26, 9, 20, 5, 24, 12, 18, 7, 22, 10, 14] {
            videos.push(make(&format!("b-{day:02}"), "channel-b", day));
        }
        let (same, others) = super::player_recommendations(&videos, &current);
        fn ids<'a>(list: &[&'a Video]) -> Vec<&'a str> {
            list.iter().map(|video| video.video_id.as_str()).collect()
        }
        assert_eq!(ids(&same), ["a-new", "a-mid"]);
        assert_eq!(others.len(), 10);
        assert_eq!(ids(&others)[0], "b-26");
        assert!(others.iter().all(|video| video.channel_id == "channel-b"));
        assert!(others
            .windows(2)
            .all(|pair| pair[0].published_at > pair[1].published_at));
        // no channel on the playing video: nothing is same-channel.
        let mut orphan = current.clone();
        orphan.channel_id.clear();
        let (same, others) = super::player_recommendations(&videos, &orphan);
        assert!(same.is_empty());
        assert_eq!(others.len(), 10);
        assert_eq!(others[0].video_id, "a-new");
    }

    #[test]
    fn player_layout_shares_the_feed_cap_and_keeps_both_recommendation_sections_on_the_right() {
        for (size, monitor, zoom) in [
            (Vec2::new(760.0, 624.0), 1920.0, 1.0),
            (Vec2::new(1920.0, 1080.0), 1920.0, 1.0),
            (Vec2::new(1200.0, 2000.0), 1920.0, 1.25),
            (Vec2::new(760.0, 624.0), 1920.0, 1.5),
        ] {
            let ctx = egui::Context::default();
            configure_ui(&ctx);
            ctx.set_zoom_factor(zoom);
            let _ = ctx.run(egui::RawInput::default(), |_| {});
            let mut videos: Vec<_> = (0..40)
                .map(|index| {
                    let mut video = synthetic_video(&format!("video {index}"));
                    video.video_id = format!("{index:011}");
                    video.channel_id = if index < 20 { "channel-a" } else { "channel-b" }.into();
                    video
                })
                .collect();
            videos[0].title = "Playing title".into();
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                playing: Some(videos[0].clone()),
                videos,
                ..Default::default()
            };
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size / zoom)),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .monitor_size = Some(Vec2::new(monitor / zoom, 2160.0 / zoom));
            let output = ctx.run(input, |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                app.header(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let available = ui.available_rect_before_wrap();
                    let content = super::content_rect(available, ctx);
                    app.feed_view(ui, ctx);
                    let bounds = app.player_bounds.unwrap();
                    assert_near(
                        content.width(),
                        (size.x / zoom - 16.0).min(monitor / zoom * 0.8),
                    );
                    assert_near(content.center().x, size.x / zoom / 2.0);
                    let scroll_width = egui::style::ScrollStyle::solid().allocated_width();
                    assert_near(
                        bounds.width(),
                        (content.width() - scroll_width - CARD_GAP) * 0.7,
                    );
                    assert_near(bounds.top(), content.top());
                    assert_near(bounds.left(), content.left());
                    // like the feed, the scrollbar hugs the window's right
                    // edge even when the centered content cap binds.
                    let scrollbar = FEED_FRAME
                        .with_borrow(|frame| frame.as_ref().and_then(|frame| frame.scrollbar))
                        .expect("reserved scrollbar");
                    assert_near(scrollbar.right(), available.right());
                    assert_near(
                        scrollbar.width(),
                        egui::style::ScrollStyle::solid().bar_width,
                    );
                });
            });
            assert!(!has_text(&output, "← Back to feed"));
            let bounds = app.player_bounds.unwrap();
            assert!(header_text(&output, "Playing title").pos.y > bounds.bottom());
            assert!(header_text(&output, "Want more?").pos.x > bounds.right());
            if has_text(&output, "For you") {
                assert!(header_text(&output, "For you").pos.x > bounds.right());
            }
            let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
            for (heading, same_channel) in [("Want more?", true), ("For you", false)] {
                if !has_text(&output, heading) {
                    continue;
                }
                let text = header_text(&output, heading);
                assert_eq!(
                    text.galley.job.sections[0].format.font_id,
                    egui::FontId::new(22.0, egui::FontFamily::Name("Signika".into()))
                );
                if let Some(first) = frame
                    .cards
                    .iter()
                    .find(|card| (card.video_id.parse::<usize>().unwrap() < 20) == same_channel)
                {
                    assert_near(
                        first.rect.top() - text.pos.y - text.galley.size().y,
                        TITLE_CARD_GAP,
                    );
                }
            }
            let same: Vec<_> = frame
                .cards
                .iter()
                .filter(|card| card.video_id.parse::<usize>().unwrap() < 20)
                .collect();
            let other: Vec<_> = frame
                .cards
                .iter()
                .filter(|card| card.video_id.parse::<usize>().unwrap() >= 20)
                .collect();
            // sections cap at 2 same-channel and 10 other-channel videos.
            assert_eq!(same.len(), 2);
            assert_eq!(other.len(), 10);
            assert!(frame
                .cards
                .iter()
                .all(|card| card.video_id != "00000000000" && card.rect.left() > bounds.right()));
        }
    }

    #[test]
    fn player_is_sixteen_by_nine_and_stays_below_the_header() {
        for size in [
            Vec2::new(760.0, 560.0 + HEADER_HEIGHT),
            Vec2::new(1100.0, 760.0),
            Vec2::new(1600.0, 600.0),
        ] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                playing: Some(synthetic_video("example")),
                ..Default::default()
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.header(ctx);
                let content = ctx.available_rect();
                assert_near(content.top(), HEADER_HEIGHT);
                assert_near(content.bottom(), size.y);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.feed_view(ui, ctx);
                });
                let bounds = app.player_bounds.unwrap();
                assert!(bounds.top() >= content.top());
                assert!(bounds.bottom() <= content.bottom());
                assert!((bounds.width() / bounds.height() - 16.0 / 9.0).abs() < 0.001);
                assert!(bounds.left() >= 0.0 && bounds.right() <= size.x);
            });
        }
    }

    #[test]
    fn player_detail_gaps_are_tight_and_channel_text_fits_the_avatar() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("example")),
            ..Default::default()
        };
        let size = Vec2::new(1100.0, 760.0);
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                app.header(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.feed_view(ui, ctx);
                });
            },
        );
        let bounds = app.player_bounds.unwrap();
        let title = header_text(&output, "example");
        assert_near(title.pos.y - bounds.bottom(), 7.0);
        let avatar = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.radius == 21.0
                        && circle.center.x < bounds.center().x
                        && circle.center.y > bounds.bottom() =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .unwrap();
        let title_bottom = title.pos.y + title.galley.size().y;
        assert_near(avatar.y - 21.0 - title_bottom, 9.0);
        let name = header_text(&output, "Example channel");
        let subscribers = header_text(&output, "Subscribers unavailable");
        assert_near(subscribers.pos.y - (name.pos.y + name.galley.size().y), 5.0);
        let text_bottom = subscribers.pos.y + subscribers.galley.size().y;
        assert!(
            text_bottom <= avatar.y + 21.0 + 0.1,
            "channel text bottom {text_bottom} below avatar bottom {} (name {}+{}, subscribers {}+{})",
            avatar.y + 21.0,
            name.pos.y,
            name.galley.size().y,
            subscribers.pos.y,
            subscribers.galley.size().y
        );
    }

    #[test]
    fn player_page_scrolls_as_one_area_over_the_recommendations() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let videos: Vec<_> = (0..40)
            .map(|index| {
                let mut video = synthetic_video(&format!("video {index}"));
                video.video_id = format!("{index:011}");
                video.channel_id = if index < 20 { "channel-a" } else { "channel-b" }.into();
                video
            })
            .collect();
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(videos[0].clone()),
            videos,
            ..Default::default()
        };
        let size = Vec2::new(1100.0, 760.0);
        let mut run = |events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.feed_view(ui, ctx);
                    });
                },
            );
            app.player_bounds.unwrap()
        };
        let first = run(vec![]);
        let pointer = egui::pos2(first.right() + 80.0, first.center().y);
        let _ = run(vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -300.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let scrolled = run(vec![]);
        assert!(
            scrolled.top() < first.top() - 50.0,
            "player bounds did not scroll with the page: {} -> {}",
            first.top(),
            scrolled.top()
        );
    }

    #[test]
    fn video_card_metrics_bound_real_galleys_at_each_zoom() {
        for zoom in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            ctx.set_zoom_factor(zoom);
            let _ = ctx.run(header_input(760.0, vec![]), |_| {});
            let mut app = FeedlessApp::default();
            let mut video = synthetic_video("short");
            for (label, rows) in [("short".to_owned(), 1), ("long title ".repeat(40), 2)] {
                video.title = label;
                let output = ctx.run(header_input(760.0, vec![]), |ctx| {
                    app.header(ctx);
                    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                    egui::CentralPanel::default().show(ctx, |ui| {
                        video_card(ui, &video, None, &mut app.images, 260.0, None);
                    });
                });
                let card = FEED_FRAME
                    .with_borrow_mut(Option::take)
                    .unwrap()
                    .cards
                    .remove(0);
                let metrics = VIDEO_CARD_METRICS;
                assert_eq!(card.rect.height(), 260.0 * 9.0 / 16.0 + 72.0);
                assert_eq!(metrics.body_height(&ctx), 72.0);
                ctx.fonts(|fonts| {
                    assert_eq!(
                        fonts
                            .row_height(&egui::FontId::proportional(metrics.title_size))
                            .ceil(),
                        20.0
                    );
                    assert_eq!(
                        fonts
                            .row_height(&egui::FontId::proportional(metrics.metadata_size))
                            .round(),
                        16.0
                    );
                });
                let title = header_text(&output, &video.title);
                assert_eq!(title.galley.rows.len(), rows);
                let metadata = header_text(&output, &video.channel_title);
                assert_near(
                    metadata.pos.y,
                    title.pos.y + title.galley.size().y + metrics.title_metadata_gap,
                );
                assert!(
                    metadata.pos.y + metadata.galley.size().y
                        <= card.rect.bottom() - metrics.bottom_padding
                );
                assert_eq!(
                    title.galley.job.sections[0].format.font_id.size,
                    metrics.title_size
                );
                assert_eq!(
                    metadata.galley.job.sections[0].format.font_id.size,
                    metrics.metadata_size
                );
            }
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| {
                for metrics in [
                    VIDEO_CARD_METRICS,
                    VideoCardMetrics {
                        title_size: 17.0,
                        metadata_size: 13.0,
                        title_rows: 3,
                        metadata_rows: 2,
                        title_metadata_gap: 7.0,
                        top_gap: 11.0,
                        bottom_padding: 9.0,
                        avatar_size: 42.0,
                        avatar_gap: 15.0,
                        thumbnail_aspect: Vec2::new(4.0, 3.0),
                        ..VIDEO_CARD_METRICS
                    },
                    VideoCardMetrics {
                        avatar_size: 100.0,
                        ..VIDEO_CARD_METRICS
                    },
                ] {
                    let title_row = ctx.fonts(|fonts| {
                        fonts.row_height(&egui::FontId::proportional(metrics.title_size))
                    });
                    assert!(
                        metrics.body_height(ctx)
                            >= metrics.top_gap + metrics.avatar_size + metrics.bottom_padding
                    );
                    assert_eq!(
                        metrics.text_gutter(),
                        metrics.avatar_size + metrics.avatar_gap
                    );
                    for width in [100.0, 260.0, 700.0] {
                        assert_eq!(
                            metrics.height(ctx, width),
                            metrics.image_height(width) + metrics.body_height(ctx)
                        );
                        for rows in 1..=metrics.title_rows {
                            let title = ctx.fonts(|fonts| {
                                fonts.layout_job(card_text_job(
                                    &"title ".repeat(100),
                                    (width - metrics.text_gutter()).max(1.0),
                                    rows,
                                    metrics.title_size,
                                    Color32::WHITE,
                                ))
                            });
                            let metadata = ctx.fonts(|fonts| {
                                fonts.layout_job(card_text_job(
                                    &"metadata ".repeat(100),
                                    (width - metrics.text_gutter()).max(1.0),
                                    metrics.metadata_rows,
                                    metrics.metadata_size,
                                    Color32::WHITE,
                                ))
                            });
                            assert_eq!(title.rows.len(), rows);
                            assert_eq!(metadata.rows.len(), metrics.metadata_rows);
                            assert!(title.size().y <= title_row.ceil() * rows as f32);
                            assert!(
                                metrics.top_gap
                                    + title.size().y
                                    + metrics.title_metadata_gap
                                    + metadata.size().y
                                    + metrics.bottom_padding
                                    <= metrics.body_height(ctx)
                            );
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn card_sizes_do_not_depend_on_title_or_channel_length() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        let short = synthetic_video("short");
        let mut long = synthetic_video(&"a long title ".repeat(100));
        long.channel_title = "a long channel ".repeat(100);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let a = ui
                    .scope(|ui| video_card(ui, &short, None, &mut images, 260.0, None))
                    .response
                    .rect;
                let b = ui
                    .scope(|ui| video_card(ui, &long, None, &mut images, 260.0, None))
                    .response
                    .rect;
                assert_eq!(a.size(), b.size());
                assert_eq!(a.width(), 260.0);
                assert_eq!(a.height(), 260.0 * 9.0 / 16.0 + 72.0);
            });
        });
    }

    #[test]
    fn card_hover_feedback_is_thumbnail_only_without_changing_activation() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        let video = synthetic_video("example");
        let mut frame = |events, enabled: bool, clipped: bool| {
            let mut activated = false;
            let output = ctx.run(header_input(760.0, events), |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                egui::CentralPanel::default().show(ctx, |ui| {
                    if !enabled {
                        ui.disable();
                    }
                    if clipped {
                        let mut clip = ui.clip_rect();
                        clip.min.x = ui.next_widget_position().x + 130.0;
                        ui.set_clip_rect(clip);
                    }
                    activated = video_card(ui, &video, None, &mut images, 260.0, None);
                });
            });
            let card = FEED_FRAME
                .with_borrow_mut(Option::take)
                .unwrap()
                .cards
                .remove(0);
            (output, card, activated)
        };
        let (output, card, _) = frame(vec![], true, false);
        let thumbnail =
            egui::Rect::from_min_size(card.rect.min, Vec2::new(260.0, 260.0 * 9.0 / 16.0));
        let outlined = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(
                    &shape.shape,
                    egui::Shape::Rect(rect) if rect.rect == thumbnail && rect.stroke.width == 2.0
                )
            })
        };
        let text_center = |label| {
            let text = header_text(&output, label);
            text.pos + text.galley.size() / 2.0
        };
        let title = text_center(&video.title);
        for (point, expected) in [
            (thumbnail.center(), true),
            (thumbnail.left_bottom() + Vec2::new(18.0, 26.0), false), // creator avatar
            (title, false),
            (text_center(&video.channel_title), false), // metadata
            (thumbnail.center_bottom() + Vec2::new(0.0, 4.0), false),
            (thumbnail.left_center() - Vec2::new(1.0, 0.0), false),
            (thumbnail.right_center() + Vec2::new(1.0, 0.0), false),
            (thumbnail.center_top() - Vec2::new(0.0, 1.0), false),
            (thumbnail.center_bottom() + Vec2::new(0.0, 1.0), false),
        ] {
            let (output, _, activated) = frame(vec![egui::Event::PointerMoved(point)], true, false);
            assert_eq!(
                output.platform_output.cursor_icon,
                if expected {
                    egui::CursorIcon::PointingHand
                } else {
                    egui::CursorIcon::Default
                },
                "pointer at {point:?}"
            );
            assert_eq!(outlined(&output), expected, "pointer at {point:?}");
            assert!(!activated);
        }
        for (enabled, clipped) in [(false, false), (true, true)] {
            let point = thumbnail.left_center() + Vec2::new(20.0, 0.0);
            // settle the changed clip/enabled state before testing hover.
            let _ = frame(vec![], enabled, clipped);
            let (output, _, activated) =
                frame(vec![egui::Event::PointerMoved(point)], enabled, clipped);
            assert_eq!(
                output.platform_output.cursor_icon,
                egui::CursorIcon::Default
            );
            assert!(!outlined(&output));
            assert!(!activated);
        }
        let _ = frame(vec![], true, false);
        for pressed in [true, false] {
            let (_, clicked_card, activated) = frame(
                vec![
                    egui::Event::PointerMoved(title),
                    egui::Event::PointerButton {
                        pos: title,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                true,
                false,
            );
            assert_eq!(clicked_card.id, card.id);
            assert_eq!(clicked_card.rect, card.rect);
            assert_eq!(clicked_card.video_id, video.video_id);
            assert_eq!(activated, !pressed);
        }
        ctx.memory_mut(|memory| memory.request_focus(card.id));
        let (output, _, _) = frame(vec![egui::Event::PointerGone], true, false);
        assert!(outlined(&output));
        assert_eq!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
        let (_, _, activated) = frame(
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
            false,
        );
        assert!(activated);
    }

    #[test]
    fn card_shapes_place_creator_details_below_thumbnail_and_duration_inside_it() {
        for (label, rows) in [("short".to_owned(), 1), ("a long title ".repeat(30), 2)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut images = images::ImageCache::default();
            let mut video = synthetic_video(&label);
            video.published_at = Utc::now() - chrono::Duration::days(2);
            video.duration = Some(123);
            video.view_count = Some(1_234);
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut images, 260.0, None);
                });
            });
            let thumbnail = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("thumbnail");
            assert_eq!(thumbnail.size(), Vec2::new(260.0, 260.0 * 9.0 / 16.0));
            let avatar = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(circle) if circle.radius == 18.0 => Some(circle),
                    _ => None,
                })
                .expect("creator initials circle");
            assert_eq!(avatar.center.x - avatar.radius, thumbnail.left());
            assert_eq!(avatar.center.y - avatar.radius, thumbnail.bottom() + 8.0);
            let text = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing text {label}"))
            };
            let title = text(&video.title);
            let creator = text(&video.channel_title);
            let metadata = text(" · 1.2K views · 2 days ago");
            assert_eq!(title.pos.x, thumbnail.left() + 48.0);
            assert_eq!(title.pos.y, thumbnail.bottom() + 8.0);
            assert_eq!(title.galley.rows.len(), rows);
            assert_eq!(title.galley.elided, rows == 2);
            assert_eq!(creator.pos.x, title.pos.x);
            assert_near(metadata.pos.x, creator.pos.x + creator.galley.size().x);
            assert_near(creator.pos.y - title.pos.y - title.galley.size().y, 3.0);
            assert_eq!(creator.pos.y, metadata.pos.y);
            assert_eq!(creator.galley.rows.len(), 1);
            assert_eq!(metadata.galley.rows.len(), 1);
            assert!(creator.galley.elided);
            assert!(!metadata.galley.elided);
            assert!(metadata.pos.x + metadata.galley.size().x <= thumbnail.right() + 0.01);
            assert!(metadata.pos.y + metadata.galley.size().y <= thumbnail.bottom() + 72.0);
            let initials = text("EC");
            assert!(initials.pos.x < title.pos.x);
            let badge = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("duration badge");
            assert!(thumbnail.contains_rect(badge));
            assert_eq!(badge.right(), thumbnail.right() - 6.0);
            assert_eq!(badge.bottom(), thumbnail.bottom() - 6.0);
            let duration = text("2:03");
            assert!(badge.contains_rect(egui::Rect::from_min_size(
                duration.pos,
                duration.galley.size()
            )));
            let duration_labels = output
                .shapes
                .iter()
                .filter(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("2:03")
                ))
                .count();
            assert_eq!(duration_labels, 1);

            video.duration = None;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut images, 260.0, None);
                });
            });
            assert!(!output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220)
            )));
        }
    }

    #[test]
    fn card_metadata_stays_bounded_with_long_channels_missing_views_and_narrow_widths() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        for width in [60.0, 100.0, 180.0, 260.0, 400.0, 700.0] {
            for channel in [String::new(), "X".into(), "a long channel ".repeat(30)] {
                for views in [None, Some(1_234), Some(u64::MAX)] {
                    let mut video = synthetic_video("short");
                    video.channel_title = channel.clone();
                    video.view_count = views;
                    video.published_at = Utc::now() - chrono::Duration::days(2);
                    let output = ctx.run(egui::RawInput::default(), |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            video_card(ui, &video, None, &mut images, width, None);
                        });
                    });
                    let title = header_text(&output, &video.title);
                    let metadata: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Text(text)
                                if text.fallback_color == ctx.style().visuals.weak_text_color() =>
                            {
                                Some((shape.clip_rect, text))
                            }
                            _ => None,
                        })
                        .collect();
                    assert!(!metadata.is_empty());
                    for (clip, text) in &metadata {
                        assert_eq!(text.galley.rows.len(), 1);
                        assert_near(text.pos.y - title.pos.y - title.galley.size().y, 3.0);
                        assert!(clip.right() <= title.pos.x + width - 48.0 + 0.01);
                        assert!(text.pos.y + text.galley.size().y <= title.pos.y - 8.0 + 72.0);
                        // a glyph can be wider than a tiny card; its paint must still be clipped.
                        let painted = egui::Rect::from_min_size(text.pos, text.galley.size())
                            .intersect(*clip);
                        assert!(painted.right() <= title.pos.x + width - 48.0 + 0.01);
                    }
                    if metadata.len() == 2 {
                        let channel = metadata[0].1;
                        let suffix = metadata[1].1;
                        assert_eq!(channel.galley.job.text, video.channel_title);
                        assert_eq!(
                            suffix.galley.job.text,
                            format!(" · {}", video_details(&video, Utc::now()))
                        );
                        assert!(!suffix.galley.elided);
                        assert_near(suffix.pos.x, channel.pos.x + channel.galley.size().x);
                        assert!(
                            suffix.pos.x + suffix.galley.size().x
                                <= title.pos.x + width - 48.0 + 0.01
                        );
                        if width == 260.0 && video.channel_title.len() > 100 && views == Some(1_234)
                        {
                            assert!(channel.galley.elided);
                        }
                    } else {
                        assert_eq!(metadata.len(), 1);
                        assert_eq!(
                            metadata[0].1.galley.job.text,
                            video_details(&video, Utc::now())
                        );
                        assert!(!metadata[0].1.galley.job.text.starts_with(" · "));
                    }
                }
            }
        }
    }

    #[test]
    fn cached_thumbnails_are_retained_and_painted_in_full_without_stretching() {
        for size in [[320, 180], [480, 360], [480, 200], [180, 320]] {
            let ctx = egui::Context::default();
            let source = "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg";
            let resolved = "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg";
            let mut video = synthetic_video("cached thumbnail");
            video.thumbnail_url = Some(source.into());
            video.duration = Some(123);
            let mut app = FeedlessApp {
                videos: vec![video.clone()],
                profile: Profile {
                    photo_url: Some(source.into()),
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut image = egui::ColorImage::new(size, Color32::WHITE);
            for (index, color) in [
                (0, Color32::RED),
                (size[0] - 1, Color32::GREEN),
                (size[0] * (size[1] - 1), Color32::BLUE),
                (size[0] * size[1] - 1, Color32::YELLOW),
            ] {
                image.pixels[index] = color;
            }
            let texture = ctx.load_texture("thumbnail", image, egui::TextureOptions::LINEAR);
            app.images.insert_texture(resolved, texture.clone());
            let avatar = ctx.load_texture(
                "avatar",
                egui::ColorImage::new([42, 42], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            app.images.insert_texture(source, avatar);
            app.retain_images();
            assert!(app.images.get(&ctx, resolved).is_some());
            assert!(
                app.images.get(&ctx, source).is_some(),
                "avatar URL was changed"
            );
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut app.images, 260.0, None);
                });
            });
            let fitted = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill_texture_id == texture.id() => Some(rect),
                    _ => None,
                })
                .expect("resolved thumbnail texture");
            let slot = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                fitted.uv,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
            );
            assert_eq!(fitted.rect.center(), slot.center());
            assert!(slot.contains_rect(fitted.rect));
            assert_near(fitted.rect.aspect_ratio(), size[0] as f32 / size[1] as f32);
            assert!(
                (fitted.rect.width() - slot.width()).abs() < 0.001
                    || (fitted.rect.height() - slot.height()).abs() < 0.001
            );
            if size == [320, 180] {
                assert_eq!(fitted.rect, slot);
            }
            let duration = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                duration.right_bottom(),
                slot.right_bottom() - Vec2::splat(6.0)
            );
        }
    }

    #[test]
    fn bundled_logos_keep_transparency_aspect_and_icon_sizes() {
        let header = image::load_from_memory(include_bytes!("../../assets/header-logo.png"))
            .unwrap()
            .into_rgba8();
        let header_dark =
            image::load_from_memory(include_bytes!("../../assets/header-logo-dark.png"))
                .unwrap()
                .into_rgba8();
        let icon_bytes = include_bytes!("../../assets/icon.png");
        let icon = image::load_from_memory(icon_bytes).unwrap().into_rgba8();
        assert_eq!(header.dimensions(), (634, 443));
        assert_eq!(header_dark.dimensions(), (634, 443));
        assert_eq!(icon.dimensions(), (256, 256));
        for image in [&header, &header_dark, &icon] {
            for x in [0, image.width() - 1] {
                for y in [0, image.height() - 1] {
                    assert_eq!(image.get_pixel(x, y).0[3], 0);
                }
            }
            let opaque: Vec<_> = image
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0[3] > 128)
                .map(|(x, y, _)| (x, y))
                .collect();
            let left = opaque.iter().map(|(x, _)| *x).min().unwrap();
            let right = opaque.iter().map(|(x, _)| *x).max().unwrap();
            let top = opaque.iter().map(|(_, y)| *y).min().unwrap();
            let bottom = opaque.iter().map(|(_, y)| *y).max().unwrap();
            assert!(left > 0 && right < image.width() - 1);
            assert!(top > 0 && bottom < image.height() - 1);
            assert!((left + right).abs_diff(image.width() - 1) <= 1);
            assert!((top + bottom).abs_diff(image.height() - 1) <= 1);
            let aspect = (right - left + 1) as f32 / (bottom - top + 1) as f32;
            assert!((aspect - 634.0 / 443.0).abs() < 0.02);
        }
        let runtime_icon = eframe::icon_data::from_png_bytes(icon_bytes).unwrap();
        assert_eq!((runtime_icon.width, runtime_icon.height), (256, 256));
        assert_eq!(runtime_icon.rgba, icon.as_raw().as_slice());

        let ico = include_bytes!("../../assets/icon.ico");
        let u16_at = |offset| u16::from_le_bytes(ico[offset..offset + 2].try_into().unwrap());
        let u32_at =
            |offset| u32::from_le_bytes(ico[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(u16_at(0), 0);
        assert_eq!(u16_at(2), 1);
        assert_eq!(u16_at(4), 7);
        for (index, size) in [16, 24, 32, 48, 64, 128, 256].into_iter().enumerate() {
            let entry = 6 + index * 16;
            let dimension = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
            assert_eq!(dimension(ico[entry]), size);
            assert_eq!(dimension(ico[entry + 1]), size);
            let offset = u32_at(entry + 12);
            let frame = image::load_from_memory(&ico[offset..offset + u32_at(entry + 8)])
                .unwrap()
                .into_rgba8();
            assert_eq!(frame.dimensions(), (size, size));
            assert_eq!(frame.get_pixel(0, 0).0[3], 0);
            if size == 256 {
                assert_eq!(frame, icon);
            }
        }
    }

    #[test]
    fn header_logo_follows_active_theme_and_reuses_texture() {
        let logos = [
            include_bytes!("../../assets/header-logo.png").as_slice(),
            include_bytes!("../../assets/header-logo-dark.png").as_slice(),
        ]
        .map(|bytes| {
            let image = image::load_from_memory(bytes).unwrap().into_rgba8();
            egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            )
        });
        assert_ne!(logos[0], logos[1]);
        for (screen, scale) in [Screen::Login, Screen::Feed]
            .into_iter()
            .flat_map(|screen| [1.0, 1.25, 1.5, 1.75, 2.0].map(|scale| (screen, scale)))
        {
            let ctx = egui::Context::default();
            configure_ui(&ctx);
            ctx.set_zoom_factor(scale);
            let _ = ctx.run(header_input(760.0, vec![]), |_| {});
            assert_near(ctx.pixels_per_point(), scale);
            let mut app = FeedlessApp {
                screen,
                ..Default::default()
            };
            let mut previous = None;
            for theme in Theme::ALL.into_iter().chain([Theme::LightViolet]) {
                crate::theme::apply_theme(&ctx, theme);
                let dark = theme.palette().dark;
                assert_eq!(app.preferences.theme, Theme::default());
                for _ in 0..2 {
                    let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
                    let logo = app.header_logo.as_ref().unwrap();
                    let upload = output
                        .textures_delta
                        .set
                        .iter()
                        .find(|(id, _)| *id == logo.id());
                    if let Some((was_dark, id)) = previous {
                        if was_dark == dark {
                            assert_eq!(logo.id(), id);
                            assert!(upload.is_none());
                            assert!(!output.textures_delta.free.contains(&id));
                        } else {
                            assert_ne!(logo.id(), id);
                            assert!(output.textures_delta.free.contains(&id));
                        }
                    }
                    if previous.is_none_or(|(was_dark, _)| was_dark != dark) {
                        let (_, delta) = upload.expect("logo uploaded on category change");
                        assert_eq!(delta.pos, None);
                        assert_eq!(
                            delta.options,
                            egui::TextureOptions::LINEAR
                                .with_mipmap_mode(Some(egui::TextureFilter::Linear))
                        );
                        match &delta.image {
                            egui::ImageData::Color(image) => {
                                assert_eq!(image.as_ref(), &logos[usize::from(dark)]);
                            }
                            _ => panic!("logo must upload color pixels"),
                        }
                    }
                    assert_eq!(
                        logo.name(),
                        if dark {
                            "header logo dark"
                        } else {
                            "header logo"
                        }
                    );
                    let (mesh, clip) = header_logo_shape(&output, &app);
                    assert!(clip.contains_rect(mesh.calc_bounds()));
                    assert_near(mesh.calc_bounds().height(), 27.0);
                    assert_near(mesh.calc_bounds().aspect_ratio(), 634.0 / 443.0);
                    previous = Some((dark, logo.id()));
                }
            }
        }
    }

    #[test]
    fn header_logo_survives_image_retention_and_logout_reset() {
        for theme in [Theme::LightViolet, Theme::DarkViolet] {
            let ctx = egui::Context::default();
            configure_ui(&ctx);
            crate::theme::apply_theme(&ctx, theme);
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                ..Default::default()
            };
            assert!(app.header_logo.is_none());
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
            let id = app.header_logo.as_ref().unwrap().id();
            app.retain_images();
            let (tx, rx) = mpsc::channel();
            app.event_rx = Some(rx);
            tx.send(Event::LoggedOut(LogoutOutcome::default())).unwrap();
            app.poll_events(&ctx);
            assert_eq!(app.screen, Screen::Login);
            for _ in 0..2 {
                let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
                assert_eq!(app.header_logo.as_ref().unwrap().id(), id);
                assert!(output
                    .textures_delta
                    .set
                    .iter()
                    .all(|(texture, _)| *texture != id));
                assert!(!output.textures_delta.free.contains(&id));
                header_logo_shape(&output, &app);
            }
        }
    }

    #[test]
    fn header_brand_returns_to_feed_while_playing() {
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("playing")),
            ..Default::default()
        };
        completed_setup(&mut app);
        let output = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let (mesh, _) = header_logo_shape(&output, &app);
        let point = mesh.calc_bounds().center();
        for events in [
            vec![egui::Event::PointerMoved(point)],
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        ] {
            let _ = ctx.run(header_input(760.0, events), |ctx| app.header(ctx));
        }
        assert!(app.playing.is_none());
        assert!(app.playback.is_none());
    }

    #[test]
    fn shared_header_has_only_brand_version_and_avatar_with_equal_side_insets() {
        for screen in [Screen::Login, Screen::Feed] {
            for (settings_open, with_photo) in [false, true]
                .into_iter()
                .flat_map(|settings| [false, true].map(|photo| (settings, photo)))
            {
                for (viewport_width, scale) in [300.0, 760.0, 1100.0]
                    .into_iter()
                    .flat_map(|width| [1.0, 1.5, 2.0].map(|scale| (width, scale)))
                {
                    let ctx = egui::Context::default();
                    apply_theme(&ctx);
                    ctx.set_zoom_factor(scale);
                    let _ = ctx.run(header_input(viewport_width, vec![]), |_| {});
                    let width = viewport_width / scale;
                    let mut app = FeedlessApp {
                        screen,
                        settings_open,
                        profile: Profile {
                            name: "a very long username ".repeat(30),
                            photo_url: None,
                        },
                        ..Default::default()
                    };
                    if with_photo {
                        let url = "https://example.com/avatar.png";
                        app.profile.photo_url = Some(url.into());
                        app.images.insert_texture(
                            url,
                            ctx.load_texture(
                                "profile",
                                egui::ColorImage::new([42, 42], Color32::WHITE),
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                    for _ in 0..2 {
                        let output = ctx.run(header_input(width, vec![]), |ctx| {
                            app.header(ctx);
                            assert_near(ctx.available_rect().top(), HEADER_HEIGHT);
                            assert_near(ctx.available_rect().bottom(), 760.0);
                        });
                        let brand = header_text(&output, "Feedless");
                        let version = header_text(&output, concat!("v", env!("CARGO_PKG_VERSION")));
                        let rendered_version =
                            version.galley.mesh_bounds.translate(version.pos.to_vec2());
                        assert_eq!(version.galley.rows.len(), 1);
                        assert_eq!(
                            version.galley.job.sections[0].format.font_id,
                            egui::FontId::proportional(12.0)
                        );
                        let (logo, clip) = header_logo_shape(&output, &app);
                        let logo_rect = logo.calc_bounds();
                        let rendered_title =
                            brand.galley.mesh_bounds.translate(brand.pos.to_vec2());
                        assert_near(logo_rect.height(), 27.0);
                        assert!(
                            app.header_logo.as_ref().unwrap().size()[1] as f32
                                >= rendered_title.height() * 3.0
                        );
                        assert_near(logo_rect.width() / logo_rect.height(), 634.0 / 443.0);
                        assert_near(logo_rect.center().y, rendered_title.center().y);
                        assert_near(logo_rect.center().y, HEADER_HEIGHT / 2.0);
                        assert_near(rendered_title.left() - logo_rect.right(), 4.0);
                        assert_near(rendered_version.left() - rendered_title.right(), 4.0);
                        assert_near(rendered_version.bottom(), rendered_title.bottom());
                        assert!(clip.contains_rect(logo_rect));
                        if width >= 300.0 {
                            assert!(clip.contains_rect(rendered_version));
                        }
                        assert!(logo.vertices.iter().all(|vertex| {
                            (0.0..=1.0).contains(&vertex.uv.x) && (0.0..=1.0).contains(&vertex.uv.y)
                        }));
                        assert_eq!(logo.vertices[0].uv, egui::pos2(0.0, 0.0));
                        assert_eq!(logo.vertices[3].uv, egui::pos2(1.0, 1.0));
                        let title_format = &brand.galley.job.sections[0].format;
                        assert_eq!(title_format.color, Color32::WHITE);
                        assert_eq!(title_format.font_id.size, 24.0);
                        assert_eq!(
                            title_format.font_id.family,
                            egui::FontFamily::Name("Signika".into())
                        );
                        assert!(brand.pos.x >= 0.0 && brand.pos.y < HEADER_HEIGHT);
                        let avatar = output.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle) if circle.radius == 21.0 => Some(
                                egui::Rect::from_center_size(circle.center, Vec2::splat(42.0)),
                            ),
                            egui::Shape::Rect(rect) if rect.rect.size() == Vec2::splat(42.0) => {
                                Some(rect.rect)
                            }
                            _ => None,
                        });
                        if screen == Screen::Login {
                            assert!(avatar.is_none());
                            continue;
                        }
                        let avatar = avatar.unwrap();
                        assert_eq!(avatar.size(), Vec2::splat(42.0));
                        assert!(avatar.right() <= width);
                        assert!(avatar.top() >= 0.0);
                        assert!(avatar.bottom() <= HEADER_HEIGHT);
                        assert_near(logo_rect.left(), width - avatar.right());
                        assert_near(avatar.center().y, HEADER_HEIGHT / 2.0);
                        let avatar_left = avatar.left();
                        assert!(clip.right() <= avatar_left - 10.0 + 0.001);
                        if width >= 300.0 {
                            assert!(rendered_title.right() < avatar_left);
                            assert!(clip.contains_rect(rendered_title));
                        }
                        assert!(!output.shapes.iter().any(|shape| matches!(
                            &shape.shape,
                            egui::Shape::Text(text)
                                if text.galley.job.text != "Feedless"
                                    && text.galley.job.text != concat!("v", env!("CARGO_PKG_VERSION"))
                                    && text.galley.job.text != initials(&app.profile.name)
                        )));
                        assert!(!output.shapes.iter().any(|shape| matches!(
                            &shape.shape,
                            egui::Shape::Rect(rect)
                                if rect.fill == Color32::from_gray(30)
                                    || rect.fill == Color32::from_gray(42)
                        )));
                    }
                }
            }
        }
    }

    #[test]
    fn avatar_opens_a_compact_constrained_popup_during_playback() {
        for with_photo in [false, true] {
            for (viewport_width, scale) in [300.0, 760.0, 1100.0]
                .into_iter()
                .flat_map(|width| [1.0, 1.5, 2.0].map(|scale| (width, scale)))
            {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                ctx.set_zoom_factor(scale);
                let _ = ctx.run(header_input(viewport_width, vec![]), |_| {});
                let width = viewport_width / scale;
                ctx.style_mut(|style| style.animation_time = 0.0);
                let mut app = FeedlessApp {
                    screen: Screen::Feed,
                    playing: Some(synthetic_video("example")),
                    ..Default::default()
                };
                completed_setup(&mut app);
                if with_photo {
                    let url = "https://example.com/avatar.png";
                    app.profile.photo_url = Some(url.into());
                    app.images.insert_texture(
                        url,
                        ctx.load_texture(
                            "profile",
                            egui::ColorImage::new([42, 42], Color32::WHITE),
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
                let output = ctx.run(header_input(width, vec![]), |ctx| app.header(ctx));
                let avatar = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Circle(circle) if circle.radius == 21.0 => Some(
                            egui::Rect::from_center_size(circle.center, Vec2::splat(42.0)),
                        ),
                        egui::Shape::Rect(rect) if rect.rect.size() == Vec2::splat(42.0) => {
                            assert_eq!(rect.rounding, egui::Rounding::same(21.0));
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("profile avatar");
                let (logo, clip) = header_logo_shape(&output, &app);
                assert_near(logo.calc_bounds().left(), width - avatar.right());
                assert!(clip.right() <= avatar.left() - 10.0 + 0.001);
                let center = avatar.center();
                assert!(center.x > width / 2.0 && center.y < HEADER_HEIGHT);
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                assert!(hovered.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Circle(circle) if circle.radius == 23.0
                )));
                for pressed in [true, false] {
                    let _ = ctx.run(
                        header_input(
                            width,
                            vec![
                                egui::Event::PointerMoved(center),
                                egui::Event::PointerButton {
                                    pos: center,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        ),
                        |ctx| app.header(ctx),
                    );
                }
                assert!(app.profile_open);
                let output = ctx.run(header_input(width, vec![]), |ctx| app.header(ctx));
                for label in ["Settings", "Log out"] {
                    let text = header_text(&output, label);
                    assert_eq!(text.galley.rows.len(), 1);
                    assert!(!text.galley.elided);
                    assert!(text.pos.y >= HEADER_HEIGHT - 8.0);
                    assert!(text.pos.x >= 0.0);
                    assert!(text.pos.x + text.galley.size().x <= width);
                }
                let popup = output
                    .shapes
                    .iter()
                    .flat_map(|shape| match &shape.shape {
                        egui::Shape::Vec(shapes) => shapes.as_slice(),
                        shape => std::slice::from_ref(shape),
                    })
                    .find_map(|shape| match shape {
                        egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.window_fill => {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("popup frame");
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 760.0))
                        .expand(1.0 / ctx.pixels_per_point())
                        .contains_rect(popup),
                    "viewport={viewport_width}, scale={scale}, width={width}, screen={:?}, popup={popup:?}",
                    ctx.screen_rect(),
                );
                assert!(popup.top() >= avatar.bottom());
                assert_near(popup.width(), 200.0_f32.min(width - 8.0));
                assert!(app.playing.is_some());
                let settings = header_text(&output, "Settings");
                let settings_center = settings.pos + settings.galley.size() / 2.0;
                let item_rect = |output: &egui::FullOutput, point| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Rect(rect)
                                if rect.rect.contains(point)
                                    && rect.rect.height() >= 32.0
                                    && rect.rect.top() >= HEADER_HEIGHT - 8.0 =>
                            {
                                Some(*rect)
                            }
                            _ => None,
                        })
                        .expect("menu item rectangle")
                };
                for label in ["Settings", "Log out"] {
                    let text = header_text(&output, label);
                    let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                    let row = item_rect(&output, bounds.center()).rect;
                    assert!(row.contains_rect(bounds));
                    assert!(popup.contains_rect(row));
                    let margin = egui::Frame::popup(&ctx.style()).total_margin().sum().x;
                    assert_near(row.width(), popup.width() - margin);
                    assert_near(row.height(), 32.0);
                    assert_near(bounds.left() - row.left(), 12.0);
                    assert!(row.right() - bounds.right() >= 12.0 - 0.1);
                    assert_eq!(text.galley.job.sections[0].leading_space, 24.0);
                    let color = text.galley.job.sections[0].format.color;
                    if label == "Settings" {
                        for radius in [2.0, 5.0] {
                            assert!(output.shapes.iter().any(|shape| matches!(
                                &shape.shape,
                                egui::Shape::Circle(circle)
                                    if circle.radius == radius
                                        && row.contains(circle.center)
                                        && circle.stroke == Stroke::new(1.5_f32, color)
                            )));
                        }
                        assert_eq!(
                            output
                                .shapes
                                .iter()
                                .filter(|shape| matches!(
                                    &shape.shape,
                                    egui::Shape::LineSegment { points, stroke }
                                        if row.contains(points[0]) && row.contains(points[1])
                                            && *stroke == Stroke::new(1.5_f32, color).into()
                                ))
                                .count(),
                            8
                        );
                    } else {
                        assert_eq!(color, Color32::from_rgb(255, 120, 120));
                        for points in [3, 4] {
                            assert!(output.shapes.iter().any(|shape| matches!(
                                &shape.shape,
                                egui::Shape::Path(path)
                                    if path.points.len() == points
                                        && path.points.iter().all(|point| row.contains(*point))
                                        && path.stroke == Stroke::new(1.5_f32, color).into()
                            )));
                        }
                    }
                }
                assert_eq!(
                    item_rect(&output, settings_center).fill,
                    Color32::TRANSPARENT
                );
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(settings_center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                let settings_rect = item_rect(&hovered, settings_center);
                assert_eq!(
                    settings_rect.fill,
                    ctx.style().visuals.widgets.hovered.weak_bg_fill
                );
                assert_eq!(settings_rect.stroke, Stroke::NONE);
                let pressed = ctx.run(
                    header_input(
                        width,
                        vec![egui::Event::PointerButton {
                            pos: settings_center,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    ),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    item_rect(&pressed, settings_center).fill,
                    ctx.style().visuals.widgets.active.weak_bg_fill
                );
                assert_eq!(item_rect(&pressed, settings_center).stroke, Stroke::NONE);
                let _ = ctx.run(
                    header_input(
                        width,
                        vec![
                            egui::Event::PointerMoved(center),
                            egui::Event::PointerButton {
                                pos: center,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    ),
                    |ctx| app.header(ctx),
                );
                assert!(!app.settings_open);
                let logout = header_text(&output, "Log out");
                let logout_center = logout.pos + logout.galley.size() / 2.0;
                let settings_row = item_rect(&output, settings_center).rect;
                let logout_row = item_rect(&output, logout_center).rect;
                assert_near(settings_row.height(), 32.0);
                assert_near(logout_row.height(), 32.0);
                let separator_y = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, .. }
                            if points[0].y > settings_row.bottom()
                                && points[0].y < logout_row.top()
                                && points[0].y == points[1].y =>
                        {
                            Some(points[0].y)
                        }
                        _ => None,
                    })
                    .expect("separator between menu rows");
                let above = separator_y - settings_row.bottom();
                let below = logout_row.top() - separator_y;
                let tolerance = 1.0 / ctx.pixels_per_point() + 0.001;
                assert!((above - 6.0).abs() <= tolerance, "gap above: {above}");
                assert!((below - 6.0).abs() <= tolerance, "gap below: {below}");
                assert!((above - below).abs() <= tolerance);
                assert_eq!(ctx.style().spacing.item_spacing.y, 10.0);
                let hovered = ctx.run(
                    header_input(width, vec![egui::Event::PointerMoved(logout_center)]),
                    |ctx| app.header(ctx),
                );
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                app.active_job = Some(ActiveJob::Subscriptions);
                for pressed in [true, false] {
                    let disabled = ctx.run(
                        header_input(
                            width,
                            vec![
                                egui::Event::PointerMoved(logout_center),
                                egui::Event::PointerButton {
                                    pos: logout_center,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                        ),
                        |ctx| app.header(ctx),
                    );
                    assert_ne!(
                        disabled.platform_output.cursor_icon,
                        egui::CursorIcon::PointingHand
                    );
                    assert_eq!(
                        item_rect(&disabled, logout_center).fill,
                        Color32::TRANSPARENT
                    );
                    let text = header_text(&disabled, "Log out");
                    let color = text.galley.rows[0].visuals.mesh.vertices[0].color;
                    assert_ne!(color, Color32::from_rgb(255, 120, 120));
                    assert!(color.r() > color.g() && color.r() > color.b());
                    let row = item_rect(&disabled, logout_center).rect;
                    assert!(disabled.shapes.iter().any(|shape| matches!(
                        &shape.shape,
                        egui::Shape::Path(path)
                            if path.points.len() == 4
                                && path.points.iter().all(|point| row.contains(*point))
                                && path.stroke == Stroke::new(1.5_f32, color).into()
                    )));
                }
                assert!(app.profile_open);
                assert!(app.playing.is_some());
                assert!(app.event_rx.is_none());
            }
        }
    }

    #[test]
    fn profile_menu_supports_keyboard_focus_and_settings_activation() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("example")),
            ..Default::default()
        };
        completed_setup(&mut app);
        let key = |key| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        // first tab reaches the clickable brand while playing; second reaches the avatar.
        let _ = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        let focused = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        let avatar = ctx
            .memory(|memory| memory.focused())
            .expect("profile focus");
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Circle(circle)
                if circle.radius == 23.0 && circle.stroke == Stroke::new(1.0_f32, VIOLET)
        )));
        assert!(focused.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::FocusGained(info)
                if info.label.as_deref() == Some("Profile menu: YouTube")
        )));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Enter)), |ctx| {
            app.header(ctx)
        });
        assert!(app.profile_open);
        let _ = ctx.run(header_input(760.0, vec![]), |ctx| app.header(ctx));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        assert_ne!(ctx.memory(|memory| memory.focused()), Some(avatar));
        let focused = ctx.run(header_input(760.0, key(egui::Key::Tab)), |ctx| {
            app.header(ctx)
        });
        assert!(focused.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::FocusGained(info)
                if info.label.as_deref() == Some("Settings")
                    && info.typ == egui::WidgetType::Button && info.enabled
        )));
        let settings = header_text(&focused, "Settings");
        let center = settings.pos + settings.galley.size() / 2.0;
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Rect(rect)
                if rect.rect.contains(center) && rect.fill == ctx.style().visuals.widgets.active.weak_bg_fill
                    && rect.stroke == Stroke::NONE
        )));
        let _ = ctx.run(header_input(760.0, key(egui::Key::Enter)), |ctx| {
            app.header(ctx)
        });
        assert!(app.settings_open);
        assert!(!app.profile_open);
        assert!(app.playing.is_some(), "settings overlays the player");
    }

    #[test]
    fn logout_menu_button_preserves_native_keyboard_and_accessible_label() {
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    profile_menu_button(ui, ProfileMenuAction::Logout, enabled).request_focus();
                });
            });
            let output = ctx.run(
                header_input(
                    760.0,
                    vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                ),
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let response = profile_menu_button(ui, ProfileMenuAction::Logout, enabled);
                        assert_eq!(response.enabled(), enabled);
                        assert_eq!(response.clicked(), enabled);
                    });
                },
            );
            assert_eq!(
                output.platform_output.events.iter().any(|event| matches!(
                    event,
                    egui::output::OutputEvent::Clicked(info)
                        if info.label.as_deref() == Some("Log out")
                            && info.typ == egui::WidgetType::Button && info.enabled
                )),
                enabled
            );
        }
    }

    #[test]
    fn preference_errors_survive_successful_feed_events_before_alert_paint() {
        for startup_read in [false, true] {
            let directory = synthetic_path("preference-feed-race").with_extension("");
            let state_path = Some(directory.join("state.json"));
            fs::create_dir_all(preferences_path(&state_path).unwrap()).unwrap();
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let owner = FeedOwnerHandle::new();
            let cancellation = owner.cancellation();
            let (tx, rx) = mpsc::channel();
            let mut app = FeedlessApp {
                screen: Screen::Feed,
                selected_channels: HashSet::from(["channel-a".into()]),
                videos: vec![synthetic_video("previous feed")],
                state_path,
                feed_owner: Some(owner),
                event_rx: Some(rx),
                active_job: Some(ActiveJob::Feed),
                error: Some("previous feed error".into()),
                ..Default::default()
            };
            completed_setup(&mut app);
            if startup_read {
                app.restore_preferences(&ctx);
            } else {
                app.set_theme(&ctx, Theme::LightTeal);
            }
            let expected_theme = if startup_read {
                Theme::DarkViolet
            } else {
                Theme::LightTeal
            };
            // restore_preferences replaced preferences with defaults
            completed_setup(&mut app);
            let preference_error = app.preference_error.clone().unwrap();
            assert!(preference_error.contains(if startup_read {
                "Could not read theme preferences"
            } else {
                "Could not save preferences"
            }));
            assert_eq!(app.error.as_deref(), Some("previous feed error"));
            tx.send(Event::Feed {
                owner: cancellation,
                result: Ok((
                    rss::FeedResult {
                        videos: vec![synthetic_video("updated feed")],
                        successful_channels: 1,
                        failed_channels: 0,
                    },
                    vec!["channel-a".into()],
                )),
            })
            .unwrap();
            let output = ctx.run(header_input(760.0, vec![]), |ctx| {
                app.poll_events(ctx);
                app.header(ctx);
                app.central_panel(ctx);
            });
            assert!(!app.busy());
            assert_eq!(app.videos[0].title, "updated feed");
            assert_eq!(
                load_state(&app.state_path).unwrap().videos[0].title,
                "updated feed"
            );
            assert_eq!(app.preferences.theme, expected_theme);
            assert_eq!(
                ctx.style().visuals.panel_fill,
                expected_theme.palette().background
            );
            assert_eq!(
                app.preference_error.as_deref(),
                Some(preference_error.as_str())
            );
            assert!(app.error.is_none());
            assert!(has_text(&output, &preference_error));
            assert!(!has_text(&output, "previous feed error"));
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn successful_preference_operations_clear_only_their_own_error() {
        let directory = synthetic_path("preference-recovery").with_extension("");
        let state_path = Some(directory.join("state.json"));
        let path = preferences_path(&state_path).unwrap();
        fs::create_dir_all(&path).unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp {
            state_path,
            error: Some("unrelated error".into()),
            ..Default::default()
        };
        completed_setup(&mut app);
        app.set_theme(&ctx, Theme::LightBlue);
        let failure = app.preference_error.clone().unwrap();
        let output = ctx.run(header_input(760.0, vec![]), |ctx| {
            app.header(ctx);
            app.central_panel(ctx);
        });
        assert!(has_text(&output, "unrelated error"));
        assert!(has_text(&output, &failure));
        fs::remove_dir(&path).unwrap();
        app.set_theme(&ctx, Theme::LightTeal);
        assert!(app.preference_error.is_none());
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
        assert_eq!(
            load_preferences(&app.state_path).unwrap().theme,
            Theme::LightTeal
        );
        let output = ctx.run(header_input(760.0, vec![]), |ctx| {
            app.header(ctx);
            app.central_panel(ctx);
        });
        assert!(has_text(&output, "unrelated error"));
        assert!(!has_text(&output, &failure));
        fs::write(&path, "{").unwrap();
        app.restore_preferences(&ctx);
        assert!(app.preference_error.is_some());
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
        save_json(
            &path,
            &Preferences {
                cookies: Default::default(),
                theme: Theme::LightRose,
                cookie_setup_completed: false,
                volume: None,
                discord_presence: false,
            },
        )
        .unwrap();
        app.restore_preferences(&ctx);
        assert!(app.preference_error.is_none());
        assert_eq!(app.preferences.theme, Theme::LightRose);
        assert_eq!(app.error.as_deref(), Some("unrelated error"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn swatches_switch_by_mouse_and_keyboard_without_applying_channels_or_cancelling_work() {
        for count in [0, 3] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let directory = synthetic_path("theme-input").with_extension("");
            let mut app = settings_app(&ctx, count);
            app.state_path = Some(directory.join("state.json"));
            app.active_job = Some(ActiveJob::Feed);
            let selection = app.selected_channels.clone();
            let owner = FeedOwnerHandle::new();
            let cancellation = owner.cancellation();
            app.feed_owner = Some(owner);
            let size = Vec2::new(760.0, 624.0);
            settings_frame(&ctx, &mut app, size, vec![]);
            let center = settings_theme(Theme::LightTeal).rect.center();
            settings_click(&ctx, &mut app, center);
            assert_eq!(app.preferences.theme, Theme::LightTeal);
            assert_eq!(
                load_preferences(&app.state_path).unwrap().theme,
                Theme::LightTeal
            );
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            assert_eq!(
                ctx.style().visuals.panel_fill,
                Theme::LightTeal.palette().background
            );
            assert!(!has_text(&output, "Apply selection"));
            let id = settings_theme(Theme::DarkAmber).id;
            ctx.memory_mut(|memory| memory.request_focus(id));
            let focused = settings_frame(&ctx, &mut app, size, vec![]);
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
            assert!(focused.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Circle(circle) if circle.radius == 21.0
            )));
            for (key, theme) in [
                (egui::Key::Enter, Theme::DarkAmber),
                (egui::Key::Space, Theme::DarkRose),
            ] {
                ctx.memory_mut(|memory| memory.request_focus(settings_theme(theme).id));
                settings_frame(&ctx, &mut app, size, vec![]);
                settings_frame(&ctx, &mut app, size, key_press(key));
                assert_eq!(app.preferences.theme, theme);
                assert_eq!(load_preferences(&app.state_path).unwrap().theme, theme);
            }
            assert!(app.settings_open);
            assert!(app.busy());
            assert!(!cancellation.load(Ordering::Relaxed));
            assert_eq!(app.selected_channels, selection);
            assert!(!app.state_path.as_ref().unwrap().exists());
            assert!(app.error.is_none());
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn keyboard_tabs_through_all_swatches_with_selected_and_hover_descriptions() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let mut app = settings_app(&ctx, 0);
        let size = Vec2::new(760.0, 624.0);
        settings_frame(&ctx, &mut app, size, vec![]);
        let mut reached = HashSet::new();
        for _ in 0..15 {
            let output = settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
            for theme in Theme::ALL {
                if ctx.memory(|memory| memory.focused()) == Some(settings_theme(theme).id) {
                    reached.insert(theme);
                    assert!(output.platform_output.events.iter().any(|event| matches!(
                        event, egui::output::OutputEvent::FocusGained(info)
                            if info.label.as_deref() == Some(format!("{} theme", theme.palette().name).as_str())
                                && info.selected == Some(theme == app.preferences.theme)
                    )));
                }
            }
        }
        assert_eq!(reached.len(), 10);
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
        settings_frame(&ctx, &mut app, size, vec![]);
        let center = settings_theme(Theme::DarkViolet).rect.center();
        for _ in 0..3 {
            settings_frame(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::PointerMoved(center)],
            );
        }
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Dark violet theme (selected)"));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Circle(circle)
                if circle.center == center && circle.radius == 19.0 && circle.stroke.width == 2.0
        )));
    }

    #[test]
    fn theme_controls_fit_below_channels_in_left_half_at_minimum_size() {
        for count in [0, 2, 100] {
            for theme in [Theme::LightViolet, Theme::DarkViolet] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                crate::theme::apply_theme(&ctx, theme);
                let mut app = settings_app(&ctx, count);
                app.preferences.theme = theme;
                app.active_job = Some(ActiveJob::Subscriptions);
                let size = Vec2::new(760.0, 624.0);
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                let heading = header_text(&output, "Theme");
                assert_near(heading.pos.x, bounds.left());
                for label in [
                    "Selected channels · click to remove",
                    "Available channels · click to add",
                ] {
                    let text = header_text(&output, label);
                    let formats = &text.galley.job.sections;
                    assert_eq!(
                        formats[0].format.font_id,
                        egui::FontId::new(18.0, egui::FontFamily::Name("Signika".into()))
                    );
                    assert_eq!(
                        formats[1].format.font_id,
                        egui::TextStyle::Body.resolve(&ctx.style()),
                    );
                    assert_eq!(
                        formats[1].format.color,
                        ctx.style().visuals.weak_text_color()
                    );
                    assert!(formats
                        .iter()
                        .all(|section| section.format.valign == egui::Align::BOTTOM));
                }
                let mut previous = None;
                for (index, option) in Theme::ALL.into_iter().enumerate() {
                    let rect = settings_theme(option).rect;
                    assert_eq!(rect.size(), Vec2::splat(44.0));
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Circle(circle)
                            if circle.center == rect.center() && circle.radius == 16.0
                                && circle.fill == option.palette().background
                    )));
                    if let Some(previous) = previous {
                        let previous: egui::Rect = previous;
                        if index % 5 == 0 {
                            assert!(rect.top() >= previous.bottom());
                            assert_near(rect.left(), bounds.left());
                        } else {
                            assert!(rect.left() >= previous.right());
                            assert_near(rect.top(), previous.top());
                        }
                    }
                    assert!(rect.right() <= bounds.center().x);
                    assert!(rect.top() >= heading.pos.y + heading.galley.size().y);
                    assert!(rect.bottom() <= bounds.bottom());
                    previous = Some(rect);
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Path(path)
                            if path.fill == option.palette().accent && path.points.len() == 25
                    )));
                }
                assert!(!has_text(&output, "Apply selection"));
                assert!(heading.pos.x + heading.galley.size().x < bounds.center().x);
                if count > 0 {
                    for channel_id in ["channel-0", "channel-1"] {
                        let row = settings_channel(channel_id).rect;
                        assert!(row.bottom() < heading.pos.y);
                        let expected = ctx
                            .style()
                            .visuals
                            .widgets
                            .inactive
                            .weak_bg_fill
                            .lerp_to_gamma(
                                Color32::BLACK,
                                if theme.palette().dark { 0.45 } else { 0.08 },
                            );
                        assert!(output.shapes.iter().any(|shape| matches!(
                            &shape.shape, egui::Shape::Rect(paint) if paint.rect == row && paint.fill == expected
                        )));
                    }
                }
            }
        }
    }

    #[test]
    fn open_settings_repaints_popup_rows_and_focus_when_palette_changes() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let directory = synthetic_path("popup-palette").with_extension("");
        let mut app = settings_app(&ctx, 4);
        app.state_path = Some(directory.join("state.json"));
        let size = Vec2::new(760.0, 624.0);
        settings_frame(&ctx, &mut app, size, vec![]);
        for theme in [
            Theme::DarkBlue,
            Theme::DarkTeal,
            Theme::LightTeal,
            Theme::LightRose,
        ] {
            settings_click(&ctx, &mut app, settings_theme(theme).rect.center());
            assert_eq!(app.preferences.theme, theme);
            assert!(app.settings_open);
            assert!(app.preference_error.is_none());
            let hovered = settings_channel("channel-0");
            let focused = settings_channel("channel-1");
            ctx.memory_mut(|memory| memory.request_focus(focused.id));
            settings_frame(
                &ctx,
                &mut app,
                size,
                vec![egui::Event::PointerMoved(hovered.rect.center())],
            );
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            let visuals = &ctx.style().visuals;
            let rects = settings_rect_shapes(&output);
            let frame = rects
                .iter()
                .find(|rect| rect.fill == visuals.window_fill)
                .expect("themed settings surface");
            assert_eq!(frame.stroke, visuals.window_stroke);
            assert!(frame.rect.contains_rect(focused.rect));
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(focused.id));
            for (channel, widget, focus) in [
                ("channel-0", visuals.widgets.hovered, false),
                ("channel-1", visuals.widgets.active, true),
                ("channel-2", visuals.widgets.inactive, false),
            ] {
                let row = settings_channel(channel).rect;
                let paint = rects
                    .iter()
                    .find(|rect| rect.rect == row)
                    .expect("channel fill");
                assert_eq!(
                    paint.fill,
                    widget.weak_bg_fill.lerp_to_gamma(
                        Color32::BLACK,
                        if theme.palette().dark { 0.45 } else { 0.08 },
                    )
                );
                assert_eq!(paint.stroke, Stroke::NONE);
                let title = header_text(&output, &format!("Channel {}", &channel[8..]));
                assert_eq!(
                    title.galley.job.sections[0].format.underline.width > 0.0,
                    focus
                );
            }
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn zoomed_settings_keep_palettes_and_close_reachable_by_pointer_and_keyboard() {
        for scale in [1.5, 2.0] {
            for count in [0, 100] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                ctx.set_zoom_factor(scale);
                let physical_size = Vec2::new(760.0, 624.0);
                let _ = settings_frame(&ctx, &mut settings_app(&ctx, 0), physical_size, vec![]);
                let size = physical_size / scale;
                let directory = synthetic_path("zoomed-settings").with_extension("");
                let mut app = settings_app(&ctx, count);
                app.state_path = Some(directory.join("state.json"));
                app.active_job = Some(ActiveJob::Subscriptions);
                ctx.style_mut(|style| {
                    style.scroll_animation = egui::style::ScrollAnimation::none()
                });
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                assert!(
                    (bounds.center().to_vec2() - size * 0.5).abs().max_elem()
                        * ctx.pixels_per_point()
                        <= 0.51,
                    "popup centering at {scale}: {bounds:?}"
                );
                let title = header_text(&output, "Settings");
                let title_rect = title.galley.rect.translate(title.pos.to_vec2());
                assert!(
                    (title_rect.center().x - bounds.center().x).abs() * ctx.pixels_per_point()
                        <= 0.51,
                    "title layout must center within half a physical pixel: {scale} {count}"
                );
                assert!(bounds.contains_rect(title_rect));
                assert!(title_rect.right() <= settings_close().rect.left());
                for label in [
                    "Selected channels · click to remove",
                    "Available channels · click to add",
                ] {
                    let text = header_text(&output, label);
                    assert!(text.pos.x >= bounds.left());
                    assert!(text.pos.x + text.galley.size().x <= bounds.right());
                }
                for channel_id in ["channel-0", "channel-1"].into_iter().take(count.min(2)) {
                    let row = settings_channel(channel_id).rect;
                    assert_eq!(row.height(), 48.0);
                    assert!(row.bottom() <= bounds.bottom());
                }
                let scroll = |delta| {
                    vec![
                        egui::Event::PointerMoved(bounds.center_bottom() - Vec2::new(0.0, 4.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: Vec2::new(0.0, delta),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                };
                assert!(!has_text(&output, "Apply selection"));
                assert!(!has_text(&output, "⟳"));
                assert!(bounds.contains_rect(settings_close().rect));
                for theme in Theme::ALL {
                    for attempt in 0..40 {
                        let swatch = settings_theme(theme);
                        if swatch.clip.contains_rect(swatch.rect) {
                            break;
                        }
                        assert!(attempt < 39, "unreachable swatch: {scale} {count} {theme:?} {:?} clip {:?} bounds {bounds:?}", swatch.rect, swatch.clip);
                        let delta = if swatch.rect.top() < swatch.clip.top() {
                            30.0
                        } else {
                            -30.0
                        };
                        settings_frame(&ctx, &mut app, size, scroll(delta));
                        settings_frame(&ctx, &mut app, size, vec![]);
                    }
                    let swatch = settings_theme(theme);
                    assert!(swatch.clip.contains_rect(swatch.rect));
                    assert!(swatch.rect.right() <= bounds.center().x);
                    settings_click(&ctx, &mut app, swatch.rect.center());
                    assert_eq!(app.preferences.theme, theme, "{scale} {count}");
                    assert!(app.settings_open);
                    settings_frame(&ctx, &mut app, size, vec![]);
                }
                for _ in 0..10 {
                    settings_frame(&ctx, &mut app, size, scroll(500.0));
                }
                ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                let mut output = settings_frame(&ctx, &mut app, size, vec![]);
                let mut reached = HashSet::new();
                for _ in 0..count + 20 {
                    settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
                    for _ in 0..20 {
                        output = settings_frame(&ctx, &mut app, size, vec![]);
                    }
                    for theme in Theme::ALL {
                        let swatch = settings_theme(theme);
                        if ctx.memory(|memory| memory.focused()) == Some(swatch.id) {
                            let rect = swatch.rect;
                            let center = rect.center();
                            assert!(swatch.clip.contains_rect(rect));
                            assert!(
                                output.shapes.iter().any(|shape| matches!(
                                    &shape.shape, egui::Shape::Circle(circle)
                                        if circle.center == center && circle.radius == 21.0
                                )),
                                "focused swatch clipped at {scale}: {theme:?}"
                            );
                            let key = if reached.len() % 2 == 0 {
                                egui::Key::Enter
                            } else {
                                egui::Key::Space
                            };
                            settings_frame(&ctx, &mut app, size, key_press(key));
                            assert_eq!(app.preferences.theme, theme);
                            reached.insert(theme);
                        }
                    }
                    if reached.len() == 10 {
                        break;
                    }
                }
                assert_eq!(reached.len(), 10, "{scale} {count}");
                let mut close_reached = false;
                for _ in 0..8 {
                    let tabbed = settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
                    let settled = settings_frame(&ctx, &mut app, size, vec![]);
                    if tabbed
                        .platform_output
                        .events
                        .iter()
                        .chain(&settled.platform_output.events)
                        .any(|event| {
                            matches!(
                                event, egui::output::OutputEvent::FocusGained(info)
                                    if info.label.as_deref() == Some("Close settings")
                            )
                        })
                    {
                        close_reached = true;
                        break;
                    }
                }
                assert!(
                    close_reached,
                    "close unreachable after swatches: {scale} {count}"
                );
                assert_eq!(
                    ctx.memory(|memory| memory.focused()),
                    Some(settings_close().id)
                );
                assert!(settings_close().clip.contains_rect(settings_close().rect));
                settings_frame(&ctx, &mut app, size, key_press(egui::Key::Enter));
                assert!(!app.settings_open);
                assert!(app.pending_feed_refresh);
                fs::remove_dir_all(directory).unwrap();
            }
        }
    }

    #[test]
    fn representative_light_and_dark_ui_render_with_semantic_colors_and_ignore_os_theme() {
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        for theme in [Theme::LightBlue, Theme::DarkViolet] {
            crate::theme::apply_theme(&ctx, theme);
            let palette = theme.palette();
            let mut app = FeedlessApp::default();
            let video = synthetic_video("Theme test title");
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 760.0),
                    )),
                    system_theme: Some(if palette.dark {
                        egui::Theme::Light
                    } else {
                        egui::Theme::Dark
                    }),
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| {
                        brand(ui);
                        alert(ui, "Theme error", true);
                        alert(ui, "Theme notice", false);
                        primary_button(ui, "Theme primary");
                        secondary_button(ui, "Theme secondary");
                        video_card(ui, &video, None, &mut app.images, 260.0, None);
                    });
                },
            );
            let visuals = &ctx.style().visuals;
            assert_eq!(visuals.dark_mode, palette.dark);
            for (label, color) in [
                ("Feedless", visuals.text_color()),
                (
                    concat!("v", env!("CARGO_PKG_VERSION")),
                    visuals.weak_text_color(),
                ),
                ("FEEDLESS", palette.accent),
                ("Theme error", visuals.error_fg_color),
                ("Theme notice", palette.accent),
                ("Theme primary", visuals.selection.stroke.color),
                ("Theme test title", visuals.text_color()),
            ] {
                assert_eq!(
                    header_text(&output, label).galley.job.sections[0]
                        .format
                        .color,
                    color
                );
            }
            assert_eq!(
                header_text(&output, "Theme secondary").fallback_color,
                visuals.widgets.inactive.text_color(),
            );
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill == palette.background
            )));
            assert_eq!(ctx.style().spacing.item_spacing, Vec2::splat(10.0));
        }
    }

    #[test]
    fn settings_close_is_plain_right_aligned_and_accessible_by_pointer_enter_and_space() {
        for theme in [Theme::LightViolet, Theme::DarkViolet] {
            for key in [egui::Key::Enter, egui::Key::Space] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                crate::theme::apply_theme(&ctx, theme);
                let mut app = settings_app(&ctx, 2);
                let size = Vec2::new(760.0, 624.0);
                let idle = settings_frame(&ctx, &mut app, size, vec![]);
                let close = settings_close();
                assert_eq!(close.rect.size(), Vec2::splat(32.0));
                assert_near(close.rect.right(), settings_content_rect(&ctx).right());
                assert!(close.clip.contains_rect(close.rect));
                assert!(!idle.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Rect(rect) if rect.rect == close.rect
                )));
                let center = close.rect.center();
                for y in [-6.0, 6.0] {
                    assert!(idle.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::LineSegment { points, stroke }
                            if *points == [center + Vec2::new(-6.0, y), center + Vec2::new(6.0, -y)]
                                && *stroke == Stroke::new(1.5_f32, ctx.style().visuals.text_color()).into()
                    )));
                }
                settings_frame(
                    &ctx,
                    &mut app,
                    size,
                    vec![egui::Event::PointerMoved(center)],
                );
                let hovered = settings_frame(&ctx, &mut app, size, vec![]);
                assert!(hovered.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Rect(rect) if rect.rect == close.rect
                        && rect.fill == ctx.style().visuals.widgets.hovered.weak_bg_fill
                        && rect.stroke == Stroke::new(1.0_f32, ctx.style().visuals.text_color().gamma_multiply(0.15))
                        && rect.rounding == egui::Rounding::same(6.0)
                )));
                assert_eq!(
                    hovered.platform_output.cursor_icon,
                    egui::CursorIcon::PointingHand
                );
                settings_frame(&ctx, &mut app, size, vec![egui::Event::PointerGone]);
                let mut focused = None;
                for _ in 0..5 {
                    let output = settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
                    if output.platform_output.events.iter().any(|event| matches!(
                        event, egui::output::OutputEvent::FocusGained(info)
                            if info.typ == egui::WidgetType::Button && info.label.as_deref() == Some("Close settings")
                    )) {
                        focused = Some(output);
                        break;
                    }
                }
                let focused = focused.expect("Tab reaches accessible Close settings button");
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(close.id));
                assert!(focused.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Rect(rect) if rect.rect == close.rect
                        && rect.fill == Color32::TRANSPARENT
                        && rect.stroke == Stroke::new(1.0_f32, ctx.style().visuals.hyperlink_color)
                )));
                let activated = settings_frame(&ctx, &mut app, size, key_press(key));
                assert!(!app.settings_open);
                assert!(activated.platform_output.events.iter().any(|event| matches!(
                    event, egui::output::OutputEvent::Clicked(info)
                        if info.typ == egui::WidgetType::Button && info.label.as_deref() == Some("Close settings")
                )));
            }
        }
    }

    fn settings_rect_shapes(output: &egui::FullOutput) -> Vec<&egui::epaint::RectShape> {
        fn collect<'a>(shape: &'a egui::Shape, rects: &mut Vec<&'a egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(rect) => rects.push(rect),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, rects);
                    }
                }
                _ => {}
            }
        }
        let mut rects = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut rects);
        }
        rects
    }

    #[test]
    fn settings_animation_coordinates_opacity_reverses_continuously_and_blocks_closing_input() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(1100.0, 760.0);
        let mut app = scrolling_app(100);
        app.subscriptions = settings_app(&ctx, 100).subscriptions;
        app.selected_channels = HashSet::from(["channel-0".into()]);
        app.open_settings(&ctx);
        let first = settings_frame_at(&ctx, &mut app, size, 0.0, vec![]);
        assert!(app.settings_visible());
        assert_eq!(
            app.settings_visibility, 0.0,
            "first opening must start transparent"
        );
        assert!(!has_text(&first, "Settings"));
        app.close_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.0, vec![]);
        assert!(!app.settings_visible(), "first-frame close must not flash");
        app.open_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.0, vec![]);
        assert!(app.settings_visible());
        assert_eq!(
            app.settings_visibility, 0.0,
            "rapid first-frame reopen stays continuous"
        );
        let assert_opacity = |output: &egui::FullOutput, opacity: f32| {
            let rects = settings_rect_shapes(output);
            assert!(
                rects.iter().any(|rect| rect.rect == ctx.screen_rect()
                    && rect.fill == Color32::from_black_alpha(184).gamma_multiply(opacity)),
                "backdrop opacity {opacity}"
            );
            let frame = egui::Frame::window(&ctx.style());
            assert!(
                rects
                    .iter()
                    .any(|rect| rect.fill == frame.fill.gamma_multiply(opacity)
                        && (rect.rect.center() - ctx.screen_rect().center()).length() < 0.1),
                "frame opacity {opacity}"
            );
            assert!(
                rects
                    .iter()
                    .any(|rect| rect.fill == frame.shadow.color.gamma_multiply(opacity)),
                "shadow opacity {opacity}"
            );
            let title = header_text(output, "Settings");
            assert_eq!(
                title.fallback_color,
                ctx.style()
                    .visuals
                    .strong_text_color()
                    .gamma_multiply(opacity),
                "content opacity {opacity}"
            );
        };
        for (time, expected) in [(0.05, 0.125), (0.10, 0.5), (0.15, 0.875), (0.20, 1.0)] {
            let output = settings_frame_at(&ctx, &mut app, size, time, vec![]);
            assert!(
                (app.settings_visibility - expected).abs() < 0.001,
                "time {time}: {}",
                app.settings_visibility
            );
            assert_opacity(&output, app.settings_visibility);
        }
        let popup = settings_content_rect(&ctx);
        let title_pos = header_text(
            &settings_frame_at(&ctx, &mut app, size, 0.21, vec![]),
            "Settings",
        )
        .pos;
        app.close_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.21, vec![]);
        assert_eq!(app.settings_visibility, 1.0);
        let refresh = app.feed_owner.as_ref().unwrap().cancellation();
        let selection = app.selected_channels.clone();
        let theme = app.preferences.theme;
        let output = settings_frame_at(&ctx, &mut app, size, 0.26, vec![]);
        assert!((app.settings_visibility - 0.875).abs() < 0.001);
        assert_opacity(&output, app.settings_visibility);
        assert_eq!(settings_content_rect(&ctx), popup);
        assert_eq!(header_text(&output, "Settings").pos, title_pos);
        let before_reverse = app.settings_visibility;
        app.open_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.26, vec![]);
        assert_eq!(
            app.settings_visibility, before_reverse,
            "opening reversal must be continuous"
        );
        settings_frame_at(&ctx, &mut app, size, 0.28, vec![]);
        assert!(app.settings_visibility > before_reverse && app.settings_visibility < 1.0);
        let before_reverse = app.settings_visibility;
        app.close_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.28, vec![]);
        assert_eq!(
            app.settings_visibility, before_reverse,
            "closing reversal must be continuous"
        );
        assert!(app.owns_feed(&refresh));
        let close = settings_close();
        let row = settings_channel("channel-1");
        let swatch = settings_theme(Theme::LightTeal);
        for record in [close, row, swatch] {
            assert!(
                !record.enabled,
                "closing control remains enabled: {record:?}"
            );
        }
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let mut time = 0.28;
        for point in [
            close.rect.center(),
            row.rect.center(),
            swatch.rect.center(),
            egui::pos2(40.0, 180.0),
            egui::pos2(size.x - 29.0, HEADER_HEIGHT / 2.0),
        ] {
            for pressed in [true, false] {
                time += 0.004;
                let output = settings_frame_at(
                    &ctx,
                    &mut app,
                    size,
                    time,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert_opacity(&output, app.settings_visibility);
                assert!(app.settings_visibility > 0.0);
                assert!(!app.settings_open);
                assert_eq!(app.selected_channels, selection);
                assert_eq!(app.preferences.theme, theme);
                assert!(!app.profile_open);
                assert!(app.playing.is_none());
                assert!(app.owns_feed(&refresh));
            }
        }
        for (id, key) in [
            (close.id, egui::Key::Enter),
            (row.id, egui::Key::Space),
            (swatch.id, egui::Key::Enter),
        ] {
            ctx.memory_mut(|memory| memory.request_focus(id));
            time += 0.004;
            settings_frame_at(&ctx, &mut app, size, time, key_press(key));
            assert!(!app.settings_open);
            assert_eq!(app.selected_channels, selection);
            assert_eq!(app.preferences.theme, theme);
            assert!(app.owns_feed(&refresh));
        }
        let (scroll_id, offset, _, _) =
            FEED_FRAME.with_borrow(|frame| frame.as_ref().unwrap().scroll.unwrap());
        for point in [
            row.rect.center(),
            swatch.rect.center(),
            egui::pos2(40.0, 180.0),
        ] {
            time += 0.004;
            settings_frame_at(
                &ctx,
                &mut app,
                size,
                time,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(0.0, -200.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            time += 0.004;
            settings_frame_at(&ctx, &mut app, size, time, vec![]);
            assert_eq!(settings_channel("channel-1").rect, row.rect);
            assert_eq!(settings_theme(Theme::LightTeal).rect, swatch.rect);
            assert_eq!(
                egui::scroll_area::State::load(&ctx, scroll_id)
                    .unwrap()
                    .offset
                    .y,
                offset
            );
        }
        time += 0.004;
        settings_frame_at(&ctx, &mut app, size, time, key_press(egui::Key::F5));
        assert!(app.owns_feed(&refresh));
        let feed = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(!feed.cards.is_empty());
        assert!(feed.cards.iter().all(|card| !card.clicked));
        settings_frame_at(&ctx, &mut app, size, 0.6, vec![]);
        assert_eq!(app.settings_visibility, 0.0);
        assert!(!app.settings_visible());
        SETTINGS_FRAME.with_borrow(|frame| {
            assert!(frame.close.is_none());
            assert!(frame.channels.is_empty());
            assert!(frame.themes.is_empty());
        });
        app.open_settings(&ctx);
        settings_frame_at(&ctx, &mut app, size, 0.6, vec![]);
        assert_eq!(
            app.settings_visibility, 0.0,
            "repeated opening must start transparent"
        );
        let output = settings_frame_at(&ctx, &mut app, size, 0.65, vec![]);
        assert!(app.settings_visibility > 0.0 && app.settings_visibility < 1.0);
        assert_opacity(&output, app.settings_visibility);
        settings_frame_at(&ctx, &mut app, size, 0.85, vec![]);
        assert_eq!(app.settings_visibility, 1.0);
        assert_eq!(settings_content_rect(&ctx), popup);
    }

    #[test]
    fn settings_popup_fits_content_and_recenters_after_resize_and_cookie_status_changes() {
        for count in [0, 2, 100] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = settings_app(&ctx, count);
            let frame = super::settings_window_frame(&ctx.style());
            assert_eq!(frame.inner_margin, ctx.style().spacing.window_margin * 3.0);
            let tall = Vec2::new(1100.0, 1000.0);
            let mut normal_height = None;
            for mode in 0..3 {
                #[cfg(windows)]
                {
                    app.cookie_status = [
                        super::CookieStatus::Connected,
                        super::CookieStatus::NotConnected,
                        super::CookieStatus::Checking,
                    ][mode];
                    app.cookie_check_error = None;
                }
                #[cfg(not(windows))]
                let _ = mode;
                for size in [tall, Vec2::new(760.0, 420.0), tall] {
                    let output = settings_frame(&ctx, &mut app, size, vec![]);
                    let popup =
                        egui::containers::AreaState::load(&ctx, egui::Id::new("settings_popup"))
                            .unwrap()
                            .rect();
                    assert!(
                        (popup.center().to_vec2() - size * 0.5).abs().max_elem()
                            * ctx.pixels_per_point()
                            <= 0.51,
                        "popup centering: {popup:?} in {size:?}"
                    );
                    assert!(ctx.screen_rect().shrink(11.0).contains_rect(popup));
                    assert_eq!(
                        header_text(&output, "Settings").galley.job.sections[0]
                            .format
                            .font_id,
                        egui::FontId::new(22.0, egui::FontFamily::Name("Signika".into()))
                    );
                    if size == tall {
                        for label in ["Theme", "YouTube cookies"] {
                            assert_eq!(
                                header_text(&output, label).galley.job.sections[0]
                                    .format
                                    .font_id,
                                egui::FontId::new(18.0, egui::FontFamily::Name("Signika".into()))
                            );
                        }
                        #[cfg(windows)]
                        {
                            assert!(has_text(&output, "Re-connect browser"));
                            assert!(
                                has_text(&output, "Connected")
                                    || has_text(&output, "Not connected")
                                    || has_text(&output, "Checking…")
                            );
                        }
                        #[cfg(not(windows))]
                        {
                            let input =
                                SETTINGS_FRAME.with_borrow(|frame| frame.final_input.unwrap());
                            assert!(input.clip.contains_rect(input.rect));
                            assert_near(settings_content_rect(&ctx).bottom(), input.rect.bottom());
                        }
                        if let Some(height) = normal_height {
                            assert_near(popup.height(), height);
                        } else {
                            normal_height = Some(popup.height());
                        }
                    }
                    let settled = settings_frame(&ctx, &mut app, size, vec![]);
                    assert_eq!(settings_content_rect(&ctx).center(), popup.center());
                    assert_eq!(
                        header_text(&settled, "Settings").pos,
                        header_text(&output, "Settings").pos
                    );
                }
            }
        }
    }

    #[cfg(windows)]
    static COOKIE_CACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(windows)]
    const SYNTHETIC_COOKIES: &[u8] =
        b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n";

    #[cfg(windows)]
    fn cookie_check_failed(
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<u8>, crate::cookie_bridge::Failure> {
        Err(crate::cookie_bridge::Failure::Disconnected)
    }

    #[cfg(windows)]
    fn cookie_check_ok(
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<u8>, crate::cookie_bridge::Failure> {
        Ok(SYNTHETIC_COOKIES.to_vec())
    }

    #[cfg(windows)]
    fn cookie_refresh_none(
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<Vec<u8>>, crate::cookie_bridge::Failure> {
        Ok(None)
    }

    #[cfg(windows)]
    fn cookie_refresh_snapshot(
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<Vec<u8>>, crate::cookie_bridge::Failure> {
        Ok(Some(SYNTHETIC_COOKIES.to_vec()))
    }

    #[cfg(windows)]
    fn popup_frame(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
                events,
                ..Default::default()
            },
            |ctx| {
                app.poll_cookie_check();
                app.cookie_setup_popup(ctx);
            },
        )
    }

    #[cfg(windows)]
    #[cfg(windows)]
    fn popup_click_label(
        ctx: &egui::Context,
        app: &mut FeedlessApp,
        size: Vec2,
        output: &egui::FullOutput,
        label: &str,
    ) -> egui::FullOutput {
        let mut owned = popup_frame(ctx, app, size, vec![]);
        // the popup re-centers when its content height changes (probe result
        // lands, detail line appears), moving buttons between passes; settle
        // first, then re-derive the click point from the settled output.
        let mut current = output;
        for _ in 0..3 {
            let point = header_text(current, label).pos
                + header_text(current, label).galley.rect.center().to_vec2();
            owned = popup_frame(ctx, app, size, vec![egui::Event::PointerMoved(point)]);
            current = &owned;
        }
        let point = header_text(&owned, label).pos
            + header_text(&owned, label).galley.rect.center().to_vec2();
        let mut clicked = None;
        for pressed in [true, false] {
            clicked = Some(popup_frame(
                ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            ));
        }
        clicked.unwrap()
    }

    #[cfg(windows)]
    fn output_contains(output: &egui::FullOutput, needle: &str) -> bool {
        output.shapes.iter().any(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.job.text.contains(needle)
            )
        })
    }

    #[cfg(windows)]
    #[test]
    fn first_run_cookie_popup_blocks_until_the_browser_is_connected() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let _ = crate::cookie_cache::forget();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let directory = synthetic_path("cookie-popup").with_extension("");
        let state = directory.join("state.json");
        let size = Vec2::new(760.0, 560.0);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            state_path: Some(state.clone()),
            cookie_checker: Some(cookie_check_failed),
            ..Default::default()
        };
        assert!(app.cookie_popup_open());
        let mut output = popup_frame(&ctx, &mut app, size, vec![]);
        for _ in 0..200 {
            output = popup_frame(&ctx, &mut app, size, vec![]);
            if app.cookie_status == super::CookieStatus::NotConnected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(has_text(&output, "Connect your browser"));
        assert!(output_contains(&output, "Load unpacked"));
        assert!(
            has_text(&output, "Not connected"),
            "probe should have failed"
        );
        let output = popup_click_label(&ctx, &mut app, size, &output, "Continue");
        assert!(!app.preferences.cookie_setup_completed);
        assert!(has_text(&output, "Connect your browser"));
        app.cookie_checker = Some(cookie_check_ok);
        let _checked = popup_click_label(&ctx, &mut app, size, &output, "Check connection");
        for _ in 0..200 {
            let _ = popup_frame(&ctx, &mut app, size, vec![]);
            if app.cookie_status == super::CookieStatus::Connected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.cookie_status, super::CookieStatus::Connected);
        let output = popup_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Connected"));
        let _ = popup_click_label(&ctx, &mut app, size, &output, "Continue");
        assert!(app.preferences.cookie_setup_completed);
        assert!(!app.cookie_popup_open());
        let saved = load_preferences(&Some(state)).unwrap();
        assert!(saved.cookie_setup_completed);
        assert_eq!(saved.cookies, crate::stream::CookieSource::ConnectedBrowser);
        let output = popup_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Connect your browser"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn startup_cookie_refresh_replaces_the_cache_only_when_the_browser_is_running() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            cookie_checker: Some(cookie_check_failed),
            cookie_refresher: Some(cookie_refresh_none),
            ..Default::default()
        };
        app.preferences.cookie_setup_completed = true;
        let _ = crate::cookie_cache::forget();
        // browser not running: silent no-op, status and cache untouched.
        app.start_cookie_refresh(&ctx);
        for _ in 0..200 {
            app.poll_cookie_refresh();
            if app.cookie_refresh.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.cookie_refresh.is_none());
        assert_eq!(app.cookie_status, super::CookieStatus::Unknown);
        assert!(crate::cookie_cache::load(&std::sync::atomic::AtomicBool::new(false)).is_none());
        // browser running: snapshot replaces the cache, still silently.
        app.cookie_refresher = Some(cookie_refresh_snapshot);
        app.start_cookie_refresh(&ctx);
        for _ in 0..200 {
            app.poll_cookie_refresh();
            if app.cookie_refresh.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.cookie_refresh.is_none());
        assert_eq!(app.cookie_status, super::CookieStatus::Unknown);
        let cached = crate::cookie_cache::load(&std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert!(String::from_utf8_lossy(&cached).contains("SAPISID"));
        // cleanup: leave no remembered session behind for other tests.
        assert!(crate::cookie_cache::forget().is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn saved_session_counts_as_connected_when_the_live_probe_fails() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let _ = crate::cookie_cache::forget();
        assert!(crate::cookie_cache::store(
            SYNTHETIC_COOKIES,
            &std::sync::atomic::AtomicBool::new(false)
        )
        .is_ok());
        assert!(crate::cookie_cache::has_valid(
            &std::sync::atomic::AtomicBool::new(false)
        ));
        let size = Vec2::new(1100.0, 1000.0);
        // Settings: indicator shows the saved session in green.
        let mut app = settings_app(&ctx, 2);
        app.cookie_checker = Some(cookie_check_failed);
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Connection via saved session"));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.fill == Color32::from_rgb(46, 158, 98)
        )));
        assert!(!has_text(&output, "Not connected"));
        // Reload validates the cache and skips the live probe entirely.
        app.cookie_status = super::CookieStatus::Unknown;
        app.reload_cookie_status(&ctx);
        assert_eq!(app.cookie_status, super::CookieStatus::SavedSession);
        assert!(app.cookie_check.is_none());
        assert!(app.cookie_check_error.is_none());
        // Forgetting the cache makes the same Reload probe live (and fail).
        assert!(crate::cookie_cache::forget().is_ok());
        assert!(!crate::cookie_cache::has_valid(
            &std::sync::atomic::AtomicBool::new(false)
        ));
        app.cookie_status = super::CookieStatus::Unknown;
        app.reload_cookie_status(&ctx);
        assert_eq!(app.cookie_status, super::CookieStatus::Checking);
        for _ in 0..200 {
            app.poll_cookie_check();
            if app.cookie_check.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.cookie_status, super::CookieStatus::NotConnected);
        // Popup: first-run live probe fails, but a saved session still
        // allows Continue there.
        assert!(crate::cookie_cache::store(
            SYNTHETIC_COOKIES,
            &std::sync::atomic::AtomicBool::new(false)
        )
        .is_ok());
        let popup_size = Vec2::new(760.0, 560.0);
        let mut popup_app = FeedlessApp {
            screen: Screen::Feed,
            cookie_checker: Some(cookie_check_failed),
            ..Default::default()
        };
        let mut output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
        for _ in 0..200 {
            output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
            if popup_app.cookie_status == super::CookieStatus::SavedSession {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(popup_app.cookie_status, super::CookieStatus::SavedSession);
        assert!(has_text(&output, "Connection via saved session"));
        let _ = popup_click_label(&ctx, &mut popup_app, popup_size, &output, "Continue");
        assert!(popup_app.preferences.cookie_setup_completed);
        assert!(!popup_app.cookie_popup_open());
        assert!(crate::cookie_cache::forget().is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn settings_cookies_show_only_status_and_reconnect() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let _ = crate::cookie_cache::forget();
        let mut app = settings_app(&ctx, 2);
        app.cookie_status = super::CookieStatus::Connected;
        let size = Vec2::new(1100.0, 1000.0);
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "YouTube cookies"));
        assert!(has_text(&output, "Connected"));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.fill == Color32::from_rgb(46, 158, 98)
        )));
        assert!(has_text(&output, "Re-connect browser"));
        for absent in [
            "Default browser",
            "Connected browser",
            "Cookies file",
            "No cookies (public videos)",
            "Remember this browser session on this PC",
            "Forget saved session",
            "Connect browser…",
        ] {
            assert!(
                !has_text(&output, absent),
                "unexpected cookie input {absent}"
            );
        }
        app.cookie_status = super::CookieStatus::NotConnected;
        app.cookie_check_error = Some("synthetic detail".into());
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Not connected"));
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.stroke.color == ctx.style().visuals.error_fg_color
        )));
        assert!(output_contains(&output, "synthetic detail"));
        // the refresh icon beside the heading re-runs the probe.
        let refresh = cookie_refresh_record();
        assert_eq!(refresh.rect.size(), Vec2::splat(24.0));
        assert!(refresh.clip.contains_rect(refresh.rect));
        settings_click(&ctx, &mut app, refresh.rect.center());
        assert_eq!(app.cookie_status, super::CookieStatus::Checking);
        let _ = settings_frame(&ctx, &mut app, size, vec![]);
        // Re-connect opens the connection popup instead of running setup directly.
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let text = header_text(&output, "Re-connect browser");
        let point = text.pos + text.galley.rect.center().to_vec2();
        settings_click(&ctx, &mut app, point);
        assert!(app.cookie_popup_forced);
        assert!(app.cookie_popup_open());
    }

    #[cfg(windows)]
    #[test]
    fn reconnect_popup_can_be_closed_after_setup_completed() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 560.0);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            cookie_checker: Some(cookie_check_failed),
            ..Default::default()
        };
        let _ = crate::cookie_cache::forget();
        app.preferences.cookie_setup_completed = true;
        app.cookie_popup_forced = true;
        assert!(app.cookie_popup_open());
        let mut output = popup_frame(&ctx, &mut app, size, vec![]);
        for _ in 0..200 {
            output = popup_frame(&ctx, &mut app, size, vec![]);
            if matches!(
                app.cookie_status,
                super::CookieStatus::NotConnected | super::CookieStatus::SavedSession
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(has_text(&output, "Connect your browser"));
        let _ = popup_click_label(&ctx, &mut app, size, &output, "Close");
        assert!(!app.cookie_popup_forced);
        assert!(!app.cookie_popup_open());
        assert!(app.preferences.cookie_setup_completed);
        let output = popup_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Connect your browser"));
    }

    #[cfg(windows)]
    #[test]
    fn cookie_popup_over_settings_dims_the_settings_window() {
        let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(1100.0, 760.0);
        let mut app = settings_app(&ctx, 2);
        app.playing = Some(synthetic_video("playing"));
        app.cookie_status = super::CookieStatus::NotConnected;
        app.cookie_popup_forced = true;
        let mut output = None;
        for _ in 0..25 {
            output = Some(ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
                    ..Default::default()
                },
                |ctx| {
                    app.header(ctx);
                    app.central_panel(ctx);
                    app.settings_popup(ctx);
                    app.cookie_setup_popup(ctx);
                },
            ));
        }
        let output = output.unwrap();
        assert!(app.settings_open && app.cookie_popup_open());
        assert!(app.playing.is_some(), "popup must not close the player");
        assert!(app.modal_visible() && app.popup_visible());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let backdrops: Vec<_> = output
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(index, shape)| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill.r() == 0
                        && rect.fill.g() == 0
                        && rect.fill.b() == 0
                        && rect.fill.a() > 0
                        && rect.rect == screen =>
                {
                    Some(index)
                }
                _ => None,
            })
            .collect();
        assert_eq!(backdrops.len(), 2, "one backdrop per modal level");
        let text_index = |label: &str| {
            output
                .shapes
                .iter()
                .position(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let settings_title = text_index("Settings");
        let cookie_title = text_index("Connect your browser");
        assert!(
            backdrops[0] < settings_title && settings_title < backdrops[1],
            "raised backdrop must paint over the settings window"
        );
        assert!(
            backdrops[1] < cookie_title,
            "cookie window sits over its backdrop"
        );
    }

    #[test]
    fn settings_channel_gutters_are_solid_reserved_and_restore_style() {
        for count in [0, 2, 100] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let original = ctx.style().spacing.scroll;
            let solid = egui::style::ScrollStyle::solid();
            let mut app = settings_app(&ctx, count);
            let size = Vec2::new(1100.0, 1000.0);
            settings_frame(&ctx, &mut app, size, vec![]);
            for selected in [true, false] {
                let scroll = settings_scroll(selected);
                assert_near(scroll.bar.rect.width(), solid.bar_width);
                assert_near(
                    scroll.bar.rect.left() - scroll.inner.right(),
                    solid.bar_inner_margin,
                );
                assert_eq!(scroll.restored_scroll, original);
                assert_eq!(scroll.bar.id, scroll.id.with(1));
                assert_near(scroll.inner.height(), 240.0);
                for index in (usize::from(!selected)..count).step_by(2) {
                    let row = settings_channel(&format!("channel-{index}"));
                    assert_near(row.rect.left(), scroll.inner.left());
                    assert_near(row.rect.right(), scroll.inner.right());
                }
                if count == 100 {
                    assert!(scroll.content_size.y > scroll.inner.height());
                }
            }
            assert_eq!(ctx.style().spacing.scroll, original);
            if count == 100 {
                let left = settings_scroll(true);
                let right = settings_scroll(false);
                settings_frame(
                    &ctx,
                    &mut app,
                    size,
                    vec![
                        egui::Event::PointerMoved(left.inner.center()),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: Vec2::new(0.0, -180.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                for _ in 0..20 {
                    settings_frame(&ctx, &mut app, size, vec![]);
                }
                assert!(settings_scroll(true).offset.y > left.offset.y);
                assert_eq!(settings_scroll(false).offset, right.offset);
                let before = settings_scroll(false);
                let point = before.bar.rect.center_bottom() - Vec2::new(0.0, 4.0);
                settings_click(&ctx, &mut app, point);
                settings_frame(&ctx, &mut app, size, vec![]);
                assert!(settings_scroll(false).offset.y > before.offset.y);
            }
        }
    }

    #[test]
    fn settings_layout_is_centered_bounded_and_scrolls_lists_independently() {
        for count in [0, 2, 100] {
            for size in [Vec2::new(760.0, 624.0), Vec2::new(1100.0, 760.0)] {
                let ctx = egui::Context::default();
                apply_theme(&ctx);
                let mut app = settings_app(&ctx, count);
                let output = settings_frame(&ctx, &mut app, size, vec![]);
                let bounds = settings_content_rect(&ctx);
                let title = header_text(&output, "Settings");
                assert!(
                    (title.pos.x + title.galley.rect.center().x - size.x / 2.0).abs()
                        * ctx.pixels_per_point()
                        <= 0.51
                );
                let selected = header_text(&output, "Selected channels · click to remove");
                let available = header_text(&output, "Available channels · click to add");
                assert!(selected.pos.x < size.x / 2.0 && available.pos.x > size.x / 2.0);
                assert_near(selected.pos.y, available.pos.y);
                let close = settings_close();
                assert_eq!(close.rect.size(), Vec2::splat(32.0));
                assert_near(close.rect.right(), bounds.right());
                assert!(bounds.contains_rect(close.rect));
                assert!(title.pos.x >= bounds.left());
                assert!(title.pos.x + title.galley.size().x <= close.rect.left());
                assert_eq!(selected.galley.rows.len(), 1);
                assert_eq!(available.galley.rows.len(), 1);
                assert!(selected.pos.x + selected.galley.size().x < size.x / 2.0);
                assert!(available.pos.x + available.galley.size().x < bounds.right());
                assert!(!has_text(&output, "description must not be drawn"));
                assert!(!has_text(&output, "Filter channels…"));
                assert!(!has_text(&output, "← Back to feed"));
                for label in [
                    "Apply selection",
                    "⟳",
                    "←",
                    "Refresh subscriptions",
                    "Back to feed",
                ] {
                    assert!(!has_text(&output, label));
                }
                if count == 0 {
                    continue;
                }
                for (index, label) in ["Channel 0", "Channel 1"].iter().enumerate() {
                    let row = settings_channel(&format!("channel-{index}")).rect;
                    assert_eq!(row.height(), 48.0);
                    assert!(output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Rect(paint) if paint.rect == row
                    )));
                    assert_eq!(row.center().x < size.x / 2.0, index == 0);
                    assert!(row.top() > selected.pos.y);
                    assert!(row.bottom() < header_text(&output, "Theme").pos.y);
                    let avatar = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle)
                                if circle.radius == 16.0 && row.contains(circle.center) =>
                            {
                                Some(circle)
                            }
                            _ => None,
                        })
                        .expect("channel initials");
                    assert!(avatar.center.x < header_text(&output, label).pos.x);
                }
                if count == 100 {
                    let right = header_text(&output, "Channel 1").pos;
                    let left = settings_channel("channel-0").rect.center();
                    let scrolled = settings_frame(
                        &ctx,
                        &mut app,
                        size,
                        vec![
                            egui::Event::PointerMoved(left),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: Vec2::new(0.0, -250.0),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    let settled = settings_frame(&ctx, &mut app, size, vec![]);
                    assert_eq!(header_text(&scrolled, "Channel 1").pos, right);
                    assert_eq!(header_text(&settled, "Channel 1").pos, right);
                    assert_eq!(settings_close().rect, close.rect);
                    assert_eq!(header_text(&settled, "Settings").pos, title.pos);
                    assert!(!has_text(&settled, "Channel 0"));
                }
            }
        }
    }

    #[test]
    fn settings_modal_keeps_feed_visible_and_blocks_background_input() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(1100.0, 760.0);
        let mut app = scrolling_app(100);
        app.error = Some("modal error".into());
        app.preference_error = Some("modal preference error".into());
        app.notice = Some("modal notice".into());
        app.open_settings(&ctx);
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let feed = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(!feed.cards.is_empty());
        let popup = egui::containers::AreaState::load(&ctx, egui::Id::new("settings_popup"))
            .unwrap()
            .rect();
        assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(popup));
        assert_near(popup.center().x, size.x / 2.0);
        assert_near(popup.center().y, size.y / 2.0);
        let backdrop = output
            .shapes
            .iter()
            .position(|shape| {
                matches!(
                    &shape.shape, egui::Shape::Rect(rect)
                        if rect.fill == Color32::from_black_alpha(184)
                            && rect.rect == ctx.screen_rect()
                )
            })
            .expect("full-screen dim backdrop");
        assert!(output.shapes[..backdrop].iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.job.text == "video 0"
        )));
        for label in [
            "Settings",
            "modal error",
            "modal preference error",
            "modal notice",
        ] {
            let texts: Vec<_> = output
                .shapes
                .iter()
                .enumerate()
                .filter_map(|(index, shape)| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some((index, text)),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), 1, "{label}");
            assert!(texts[0].0 > backdrop);
            assert!(popup.contains_rect(egui::Rect::from_min_size(
                texts[0].1.pos,
                texts[0].1.galley.size()
            )));
        }
        let background = feed
            .cards
            .iter()
            .map(|card| egui::pos2(card.rect.left() + 32.0, card.rect.center().y))
            .find(|pos| feed.scroll.unwrap().3.contains(*pos) && !popup.contains(*pos))
            .expect("visible feed card outside the popup");
        assert!(!popup.contains(background));
        FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
        settings_click(&ctx, &mut app, background);
        let clicked = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        assert!(clicked
            .cards
            .iter()
            .any(|card| card.rect.contains(background)));
        assert!(clicked.cards.iter().all(|card| !card.clicked));
        assert_eq!(app.error.as_deref(), Some("modal error"));
        assert!(app.playing.is_none());
        settings_click(
            &ctx,
            &mut app,
            egui::pos2(size.x - 29.0, HEADER_HEIGHT / 2.0),
        );
        assert!(!app.profile_open);
        let (scroll_id, offset, _, _) = feed.scroll.unwrap();
        settings_frame(
            &ctx,
            &mut app,
            size,
            vec![
                egui::Event::PointerMoved(background),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -400.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(
            egui::scroll_area::State::load(&ctx, scroll_id)
                .unwrap()
                .offset
                .y,
            offset
        );
        let mut reached = HashSet::new();
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
            if let Some(id) = ctx.memory(|memory| memory.focused()) {
                assert!(!feed.cards.iter().any(|card| card.id == id));
                for theme in Theme::ALL {
                    if id == settings_theme(theme).id {
                        reached.insert(theme);
                    }
                }
            }
        }
        assert_eq!(reached.len(), 10);
        assert!(app.settings_open);
    }

    #[test]
    fn settings_discord_toggle_in_right_column_flips_and_persists_preference() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(1100.0, 760.0);
        let mut app = settings_app(&ctx, 2);
        let path = synthetic_path("discord-toggle");
        app.state_path = Some(path.clone());
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(has_text(&output, "Discord Rich Presence"));
        let available = header_text(&output, "Available channels · click to add");
        let toggle = settings_discord_toggle();
        assert!(toggle.rect.center().x > size.x / 2.0);
        assert!(toggle.rect.left() >= available.pos.x - 1.0);
        assert!(toggle.rect.top() > available.pos.y);
        assert!(!app.preferences.discord_presence);
        settings_click(&ctx, &mut app, settings_discord_toggle().rect.center());
        assert!(app.preferences.discord_presence);
        assert!(
            load_preferences(&Some(path.clone()))
                .unwrap()
                .discord_presence
        );
        settings_click(&ctx, &mut app, settings_discord_toggle().rect.center());
        assert!(!app.preferences.discord_presence);
        assert!(
            !load_preferences(&Some(path.clone()))
                .unwrap()
                .discord_presence
        );
        let preferences = preferences_path(&app.state_path).unwrap();
        if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        if preferences.exists() {
            fs::remove_file(preferences).unwrap();
        }
    }

    #[test]
    fn settings_rows_save_immediately_and_close_refreshes_once_including_empty_selection() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(&ctx, 2);
        let path = synthetic_path("settings-selection");
        app.state_path = Some(path.clone());
        let owner = FeedOwnerHandle::new();
        let cancelled = owner.cancellation();
        app.feed_owner = Some(owner);
        app.active_job = Some(ActiveJob::Feed);
        app.videos.push(synthetic_video("old feed"));
        let original = app.selected_channels.clone();
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        assert!(!has_text(&output, "Apply selection"));
        let row = settings_channel("channel-1").rect;
        let output = settings_click(
            &ctx,
            &mut app,
            egui::pos2(row.right() - 12.0, row.center().y),
        );
        assert_eq!(app.selected_channels.len(), 2);
        assert!(!has_text(&output, "Apply selection"));
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(!app.busy());
        assert!(app.videos.is_empty());
        assert_eq!(
            load_state(&Some(path.clone()))
                .unwrap()
                .selected_channels
                .into_iter()
                .collect::<HashSet<_>>(),
            app.selected_channels
        );
        app.open_settings(&ctx);
        settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(app.selected_channels.len(), 2);
        let row = settings_channel("channel-1").rect;
        assert!(row.center().x < size.x / 2.0);
        settings_click(
            &ctx,
            &mut app,
            egui::pos2(row.left() + 24.0, row.center().y),
        );
        assert_eq!(app.selected_channels, original);
        assert_eq!(
            load_state(&Some(path.clone()))
                .unwrap()
                .selected_channels
                .into_iter()
                .collect::<HashSet<_>>(),
            original
        );
        settings_frame(&ctx, &mut app, size, vec![]);
        settings_click(&ctx, &mut app, settings_close().rect.center());
        assert!(!app.settings_open);
        assert_eq!(app.active_job, Some(ActiveJob::Feed));
        let refresh = app.feed_owner.as_ref().unwrap().cancellation();
        // invalid synthetic channel IDs prevent real requests; do not poll the worker.
        settings_click(&ctx, &mut app, settings_close().rect.center());
        assert!(app.owns_feed(&refresh));
        assert!(!refresh.load(Ordering::Relaxed));
        app.open_settings(&ctx);
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, size, vec![]);
        }
        settings_click(&ctx, &mut app, settings_channel("channel-0").rect.center());
        assert!(refresh.load(Ordering::Relaxed));
        assert!(app.selected_channels.is_empty());
        assert!(!app.busy());
        assert!(load_state(&Some(path.clone()))
            .unwrap()
            .selected_channels
            .is_empty());
        settings_click(&ctx, &mut app, settings_close().rect.center());
        assert!(!app.settings_open);
        assert!(!app.busy());
        assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
        app.notice = None;
        app.open_settings(&ctx);
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, size, vec![]);
        }
        settings_click(&ctx, &mut app, settings_close().rect.center());
        assert!(!app.settings_open);
        assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_rows_support_keyboard_focus_and_retain_all_channel_avatars() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(&ctx, 2);
        let mut ids = Vec::new();
        for channel in &mut app.subscriptions {
            let url = format!("https://example.com/{}.png", channel.channel_id);
            let texture = ctx.load_texture(
                &url,
                egui::ColorImage::new([32, 32], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            ids.push(texture.id());
            app.images.insert_texture(&url, texture);
            channel.thumbnail_url = Some(url);
        }
        app.retain_images();
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        for (index, texture_id) in ids.iter().enumerate() {
            let row = settings_channel(&format!("channel-{index}")).rect;
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Rect(rect) if rect.fill_texture_id == *texture_id && row.contains_rect(rect.rect) && rect.rounding == egui::Rounding::same(16.0)
            )));
        }
        let id = settings_channel("channel-1").id;
        ctx.memory_mut(|memory| memory.request_focus(id));
        let focused = settings_frame(&ctx, &mut app, size, vec![]);
        let row = settings_channel("channel-1");
        assert_eq!(row.id, id);
        assert!(row.clip.contains_rect(row.rect));
        assert!(focused.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect) if rect.rect == row.rect && rect.rect.height() == 48.0 && rect.stroke == Stroke::NONE
        )));
        assert!(
            header_text(&focused, "Channel 1").galley.job.sections[0]
                .format
                .underline
                .width
                > 0.0
        );
        let output = settings_frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.selected_channels.contains("channel-1"));
        assert!(output.platform_output.events.iter().any(|event| matches!(
            event, egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some("Move Channel 1 to selected channels") && info.typ == egui::WidgetType::Button
        )));
        settings_frame(&ctx, &mut app, size, vec![]);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
        for (channel, texture_id) in app.subscriptions.iter().zip(ids) {
            assert_eq!(
                app.images
                    .get(&ctx, channel.thumbnail_url.as_deref().unwrap())
                    .unwrap()
                    .id(),
                texture_id
            );
        }
    }

    #[test]
    fn settings_keyboard_reaches_and_moves_channels_below_both_viewports() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(&ctx, 100);
        settings_frame(&ctx, &mut app, size, vec![]);
        let ids: HashMap<_, _> = SETTINGS_FRAME.with_borrow(|frame| {
            frame
                .channels
                .iter()
                .map(|(channel_id, record)| (record.id, channel_id.clone()))
                .collect()
        });
        let key = |key| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        settings_frame(&ctx, &mut app, size, vec![]);
        let mut reached = HashSet::new();
        for _ in 0..110 {
            settings_frame(&ctx, &mut app, size, key(egui::Key::Tab));
            settings_frame(&ctx, &mut app, size, vec![]);
            settings_frame(&ctx, &mut app, size, vec![]);
            if let Some(channel_id) = ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ids.get(&id))
            {
                reached.insert(channel_id.clone());
                let response = settings_channel(channel_id);
                let row = response.rect;
                assert!(response.clip.contains_rect(row));
                assert!(row.top() >= HEADER_HEIGHT);
                assert!(row.bottom() <= size.y);
                if reached.len() == ids.len() {
                    break;
                }
            }
        }
        assert_eq!(reached.len(), ids.len(), "reached={reached:?}");
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(settings_channel("channel-99").id),
        );
        settings_frame(&ctx, &mut app, size, key(egui::Key::Enter));
        assert!(app.selected_channels.contains("channel-99"));
        assert_eq!(app.selected_channels.len(), 51);
    }

    #[test]
    fn settings_recordings_distinguish_duplicate_titles_and_follow_channel_identity() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(&ctx, 3);
        for channel in &mut app.subscriptions {
            channel.title = "same title".into();
        }
        settings_frame(&ctx, &mut app, size, vec![]);
        let before: Vec<_> = (0..3)
            .map(|index| settings_channel(&format!("channel-{index}")))
            .collect();
        assert_ne!(before[0].id, before[1].id);
        assert_ne!(before[0].id, before[2].id);
        assert_ne!(before[1].id, before[2].id);
        settings_click(&ctx, &mut app, before[2].rect.center());
        assert_eq!(app.selected_channels, HashSet::from(["channel-0".into()]));
        app.subscriptions[2].title = "renamed channel".into();
        app.subscriptions.swap(0, 2);
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        for (index, previous) in before.iter().enumerate() {
            assert_eq!(
                settings_channel(&format!("channel-{index}")).id,
                previous.id
            );
        }
        let moved = settings_channel("channel-2");
        assert!(before[2].rect.center().x < size.x / 2.0);
        assert!(moved.rect.center().x > size.x / 2.0);
        assert!(moved.clip.contains_rect(moved.rect));
        assert!(has_text(&output, "renamed channel"));
        settings_click(&ctx, &mut app, moved.rect.center());
        assert_eq!(
            app.selected_channels,
            HashSet::from(["channel-0".into(), "channel-2".into()])
        );
    }

    #[test]
    fn settings_recordings_reset_when_closed_and_between_discarded_passes() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let size = Vec2::new(760.0, 624.0);
        let mut app = settings_app(&ctx, 3);
        settings_frame(&ctx, &mut app, size, vec![]);
        SETTINGS_FRAME.with_borrow(|frame| {
            assert_eq!(frame.channels.len(), 3);
            assert_eq!(frame.themes.len(), 10);
        });
        app.settings_open = false;
        settings_frame(&ctx, &mut app, size, vec![]);
        SETTINGS_FRAME.with_borrow(|frame| {
            assert!(frame.close.is_some());
            assert_eq!(frame.channels.len(), 3);
            assert_eq!(frame.themes.len(), 10);
        });
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, size, vec![]);
        }
        assert!(!app.settings_visible());
        SETTINGS_FRAME.with_borrow(|frame| {
            assert!(frame.close.is_none());
            assert!(frame.channels.is_empty());
            assert!(frame.themes.is_empty());
        });
        let mut passes = 0;
        let output = ctx.run(header_input(760.0, vec![]), |ctx| {
            passes += 1;
            app.settings_open = true;
            app.settings_animation(ctx);
            app.header(ctx);
            app.central_panel(ctx);
            app.settings_popup(ctx);
            if passes == 1 {
                SETTINGS_FRAME.with_borrow(|frame| assert_eq!(frame.channels.len(), 3));
                app.subscriptions.truncate(1);
                ctx.request_discard("verify settings recordings use the latest pass");
            }
        });
        assert_eq!(output.platform_output.num_completed_passes, 2);
        SETTINGS_FRAME.with_borrow(|frame| {
            assert_eq!(frame.channels.len(), 1);
            assert!(frame.channels.contains_key("channel-0"));
            assert_eq!(frame.themes.len(), 10);
        });
    }

    #[test]
    fn settings_recordings_capture_real_clips_for_offscreen_disabled_and_sizing_rows() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = settings_app(&ctx, 100);
        settings_frame(&ctx, &mut app, Vec2::new(760.0, 624.0), vec![]);
        let offscreen = settings_channel("channel-98");
        assert!(!offscreen.clip.intersects(offscreen.rect));
        assert!(settings_channel("channel-0")
            .clip
            .contains_rect(settings_channel("channel-0").rect));
        app.settings_open = false;
        for _ in 0..20 {
            settings_frame(&ctx, &mut app, Vec2::new(760.0, 624.0), vec![]);
        }
        for sizing in [false, true] {
            let _ = ctx.run(header_input(760.0, vec![]), |ctx| {
                // use the same per-pass reset as the app before exercising isolated widgets.
                app.settings_open = false;
                app.settings_popup(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut builder = egui::UiBuilder::new();
                    if sizing {
                        builder = builder.sizing_pass().invisible();
                    }
                    ui.scope_builder(builder, |ui| {
                        ui.disable();
                        let clip = egui::Rect::from_min_size(
                            ui.next_widget_position(),
                            Vec2::new(80.0, 20.0),
                        );
                        ui.set_clip_rect(clip);
                        let row = super::settings_channel_row(
                            ui,
                            &app.subscriptions[0],
                            &mut app.images,
                            true,
                        );
                        let swatch = super::theme_swatch(ui, Theme::DarkViolet, true);
                        assert!(!row.enabled());
                        assert!(!swatch.enabled());
                        assert_eq!(ui.is_sizing_pass(), sizing);
                        for (record, response) in [
                            (settings_channel("channel-0"), row),
                            (settings_theme(Theme::DarkViolet), swatch),
                        ] {
                            assert_eq!(record.id, response.id);
                            assert_eq!(record.rect, response.rect);
                            assert_eq!(record.clip, ui.clip_rect());
                            assert!(!record.clip.contains_rect(record.rect));
                        }
                    });
                });
            });
            SETTINGS_FRAME.with_borrow(|frame| {
                assert_eq!(frame.channels.len(), 1);
                assert_eq!(frame.themes.len(), 1);
            });
        }
    }

    #[test]
    fn settings_have_no_manual_refresh_while_busy_or_without_oauth_client() {
        for (busy, client) in [(true, true), (false, false)] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = settings_app(&ctx, 0);
            app.active_job = busy.then_some(ActiveJob::Subscriptions);
            if client {
                app.client = Some(OAuthClient {
                    client_id: "synthetic".into(),
                    client_secret: "synthetic".into(),
                });
            }
            let output = settings_frame(&ctx, &mut app, Vec2::new(760.0, 624.0), vec![]);
            for label in [
                "⟳",
                "Refresh subscriptions",
                "Connect Google to import subscriptions",
                "Apply selection",
                "←",
                "Back to feed",
            ] {
                assert!(!has_text(&output, label));
            }
            assert_eq!(app.busy(), busy);
            assert!(app.event_rx.is_none());
            assert!(app.error.is_none());
        }
    }
}
