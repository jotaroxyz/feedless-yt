use super::super::format::{
    creator_photo_url, format_duration, video_details, video_thumbnail_url,
};
use super::super::workspace::Workspace;
use super::widgets::{avatar, card_text_job, hover_amount};
use crate::data::model::{watched_fraction_for, Video};
use crate::design::images;
use crate::design::tokens::{FONT_SMALL, RADIUS_MD, SPACE_LG, SPACE_MD, SPACE_SM};
use chrono::Utc;
use eframe::egui::{self, Color32, Stroke, Vec2};

#[derive(Clone, Copy)]
pub(in crate::app::ui) struct VideoCardMetrics {
    pub(in crate::app::ui) title_size: f32,
    pub(in crate::app::ui) metadata_size: f32,
    pub(in crate::app::ui) initials_size: f32,
    pub(in crate::app::ui) title_rows: usize,
    pub(in crate::app::ui) metadata_rows: usize,
    pub(in crate::app::ui) avatar_size: f32,
    pub(in crate::app::ui) avatar_gap: f32,
    pub(in crate::app::ui) top_gap: f32,
    pub(in crate::app::ui) title_metadata_gap: f32,
    pub(in crate::app::ui) bottom_padding: f32,
    pub(in crate::app::ui) thumbnail_aspect: Vec2,
}

pub(in crate::app::ui) const VIDEO_CARD_METRICS: VideoCardMetrics = VideoCardMetrics {
    title_size: 15.0,
    metadata_size: FONT_SMALL,
    initials_size: 13.0,
    title_rows: 2,
    metadata_rows: 1,
    avatar_size: 36.0,
    avatar_gap: SPACE_MD,
    top_gap: SPACE_SM,
    title_metadata_gap: 3.0,
    bottom_padding: 5.0,
    thumbnail_aspect: Vec2::new(16.0, 9.0),
};

impl VideoCardMetrics {
    pub(in crate::app::ui) fn image_height(self, width: f32) -> f32 {
        width * self.thumbnail_aspect.y / self.thumbnail_aspect.x
    }

    pub(in crate::app::ui) fn text_gutter(self) -> f32 {
        self.avatar_size + self.avatar_gap
    }

    pub(in crate::app::ui) fn body_height(self, ctx: &egui::Context) -> f32 {
        let text_height = ctx.fonts(|fonts| {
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

    pub(in crate::app::ui) fn height(self, ctx: &egui::Context, width: f32) -> f32 {
        self.image_height(width) + self.body_height(ctx)
    }
}

pub(in crate::app::ui) const CARD_GAP: f32 = SPACE_LG;

pub(in crate::app::ui) fn watched_bar(
    image_rect: egui::Rect,
    fraction: Option<f32>,
) -> Option<(egui::Rect, egui::Rounding)> {
    let fraction = fraction.filter(|fraction| *fraction > 0.0)?.clamp(0.0, 1.0);
    let bar_height = 4.0;
    let rect = egui::Rect::from_min_size(
        egui::pos2(image_rect.left(), image_rect.bottom() - bar_height),
        Vec2::new(image_rect.width() * fraction, bar_height),
    );
    let rounding = egui::Rounding {
        nw: 0.0,
        ne: 0.0,
        sw: RADIUS_MD,
        se: if fraction >= 1.0 { RADIUS_MD } else { 0.0 },
    };
    Some((rect, rounding))
}

pub(in crate::app::ui) fn video_card(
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
        egui::Id::new(("video", &video.video_id)),
        if ui.is_enabled() {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &video.title)
    });
    let thumbnail_hovered = response.hovered() && ui.rect_contains_pointer(image_rect);
    if thumbnail_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let texture = video_thumbnail_url(video).and_then(|url| images.get(ui.ctx(), &url));
        ui.painter()
            .rect_filled(image_rect, RADIUS_MD, ui.visuals().faint_bg_color);
        if let Some(texture) = texture {
            let size = texture.size_vec2();
            let scale = (image_rect.width() / size.x).min(image_rect.height() / size.y);
            let fitted = egui::Rect::from_center_size(image_rect.center(), size * scale);
            egui::Image::new(&texture)
                .rounding(RADIUS_MD)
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
                RADIUS_MD,
                Stroke::new(
                    2.0_f32,
                    ui.visuals()
                        .hyperlink_color
                        .gamma_multiply(if response.has_focus() { 1.0 } else { amount }),
                ),
            );
        }
        if let Some((bar_rect, rounding)) = watched_bar(image_rect, watched_fraction) {
            ui.painter().rect_filled(bar_rect, rounding, Color32::RED);
        }
        if let Some(duration) = video.duration {
            let galley = ui.painter().layout_no_wrap(
                format_duration(duration),
                egui::FontId::proportional(FONT_SMALL),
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
        let avatar_rect = egui::Rect::from_min_size(
            rect.min + Vec2::new(0.0, image_height + metrics.top_gap),
            Vec2::splat(metrics.avatar_size),
        );
        let texture = creator_photo.and_then(|url| images.get(ui.ctx(), url));
        avatar(
            ui,
            avatar_rect,
            texture.as_ref(),
            &video.channel_title,
            metrics.initials_size,
        );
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

pub(in crate::app::ui) fn feed_card(
    ui: &mut egui::Ui,
    video: &Video,
    workspace: &Workspace,
    images: &mut images::ImageCache,
    width: f32,
) -> bool {
    video_card(
        ui,
        video,
        creator_photo_url(video, &workspace.subscriptions),
        images,
        width,
        watched_fraction_for(&workspace.watch_progress, video),
    )
}
