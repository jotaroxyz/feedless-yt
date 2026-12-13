#[cfg(windows)]
pub(in crate::app::ui) use super::super::super::Services;
pub(in crate::app::ui) use super::super::super::{
    ActiveJob, CancelToken, Event, FeedlessApp, LogoutOutcome, PlaybackState, Screen, HEADER_HEIGHT,
};
pub(in crate::app::ui) use super::super::{
    alert, brand, card_text_job, content_rect, grid_layout, primary_button, profile_menu_button,
    secondary_button, video_card, watched_bar, ProfileMenuAction, VideoCardMetrics, CARD_GAP,
    FEED_HEADING_GAP, FEED_PADDING, TITLE_CARD_GAP, VIDEO_CARD_METRICS,
};
pub(in crate::app::ui) use crate::app::format::{initials, video_details};
pub(in crate::app::ui) use crate::data::model::{Profile, Subscription, Video, WatchProgress};
pub(in crate::app::ui) use crate::data::preferences::Preferences;
pub(in crate::app::ui) use crate::design::images;
pub(in crate::app::ui) use crate::design::theme::{configure_ui, Theme};
pub(in crate::app::ui) use crate::design::tokens::FONT_HEADING;
pub(in crate::app::ui) use crate::feed::auth::OAuthClient;
pub(in crate::app::ui) use crate::feed::rss;
pub(in crate::app::ui) use crate::platform::storage::{
    load_preferences, load_state, preferences_path, save_json,
};
pub(in crate::app::ui) use chrono::{DateTime, Utc};
pub(in crate::app::ui) use eframe::egui::{self, Color32, Stroke, Vec2};
#[cfg(windows)]
pub(in crate::app::ui) use std::sync::Arc;
pub(in crate::app::ui) use std::{
    collections::HashSet, fs, path::PathBuf, sync::atomic::Ordering, sync::mpsc,
};

pub(in crate::app::ui) const VIOLET: Color32 = Color32::from_rgb(180, 78, 255);

/// interaction id every video card registers under; independent of the
/// surrounding `Ui` so tests read the card egui actually laid out.
pub(in crate::app::ui) fn card_id(video_id: &str) -> egui::Id {
    egui::Id::new(("video", video_id))
}

/// response of a control the last frame registered under `id`.
pub(in crate::app::ui) fn control(ctx: &egui::Context, id: egui::Id) -> egui::Response {
    ctx.read_response(id)
        .unwrap_or_else(|| panic!("missing control {id:?}"))
}

/// egui clips a widget's interaction rect to the surrounding clip rect, so an
/// untouched interaction rect means the control was fully inside it.
pub(in crate::app::ui) fn fully_visible(response: &egui::Response) -> bool {
    response.interact_rect.contains_rect(response.rect)
}

pub(in crate::app::ui) fn settings_close(ctx: &egui::Context) -> egui::Response {
    control(ctx, egui::Id::new("settings_close"))
}

pub(in crate::app::ui) fn settings_channel(
    ctx: &egui::Context,
    channel_id: &str,
) -> egui::Response {
    control(ctx, egui::Id::new(("settings_channel", channel_id)))
}

pub(in crate::app::ui) fn settings_theme(ctx: &egui::Context, theme: Theme) -> egui::Response {
    control(ctx, egui::Id::new(("theme", theme)))
}

pub(in crate::app::ui) fn settings_discord_toggle(ctx: &egui::Context) -> egui::Response {
    control(ctx, egui::Id::new("discord_presence_switch"))
}

#[cfg(windows)]
pub(in crate::app::ui) fn cookie_refresh(ctx: &egui::Context) -> egui::Response {
    control(ctx, egui::Id::new("cookie_refresh"))
}

#[derive(Clone, Copy, Debug)]
pub(in crate::app::ui) struct FeedCard {
    pub(in crate::app::ui) rect: egui::Rect,
    pub(in crate::app::ui) interact: egui::Rect,
}

impl PartialEq for FeedCard {
    fn eq(&self, other: &Self) -> bool {
        self.rect == other.rect && self.interact == other.interact
    }
}

impl FeedCard {
    /// any part of the card inside its clip rect.
    pub(in crate::app::ui) fn visible(&self) -> bool {
        self.interact.is_positive()
    }
}

/// cards the last frame constructed, in document order.
pub(in crate::app::ui) fn feed_cards(
    ctx: &egui::Context,
    app: &FeedlessApp,
) -> Vec<(String, FeedCard)> {
    let mut seen = HashSet::new();
    let mut cards: Vec<(String, FeedCard)> = app
        .videos
        .iter()
        .chain(&app.watch_history)
        .filter(|video| seen.insert(video.video_id.as_str()))
        .filter_map(|video| {
            ctx.read_response(card_id(&video.video_id)).map(|response| {
                (
                    video.video_id.clone(),
                    FeedCard {
                        rect: response.rect,
                        interact: response.interact_rect,
                    },
                )
            })
        })
        .collect();
    cards.sort_by(|(_, left), (_, right)| {
        left.rect
            .top()
            .total_cmp(&right.rect.top())
            .then_with(|| left.rect.left().total_cmp(&right.rect.left()))
    });
    cards
}

/// feed geometry re-derived from `grid_layout`, `VideoCardMetrics`, and the
/// section-heading font.
#[derive(Clone, Copy, Debug)]
pub(in crate::app::ui) struct FeedLayout {
    pub(in crate::app::ui) available: egui::Rect,
    pub(in crate::app::ui) content: egui::Rect,
    pub(in crate::app::ui) inner_width: f32,
    pub(in crate::app::ui) columns: usize,
    pub(in crate::app::ui) width: f32,
    pub(in crate::app::ui) pitch: f32,
    pub(in crate::app::ui) prefix: f32,
}

impl FeedLayout {
    pub(in crate::app::ui) fn scroll_style(&self) -> egui::style::ScrollStyle {
        egui::style::ScrollStyle::solid()
    }

    /// the scroll area's inner rect, scrollbar gutter reserved.
    pub(in crate::app::ui) fn viewport(&self) -> egui::Rect {
        self.available
            .with_max_x(self.available.right() - self.scroll_style().allocated_width())
    }

    /// grid row a card was laid out in for the given scroll offset.
    pub(in crate::app::ui) fn row(&self, card: &FeedCard, offset: f32) -> usize {
        ((card.rect.top() + offset - self.viewport().top() - self.prefix) / self.pitch)
            .round()
            .max(0.0) as usize
    }
}

fn heading_height(ctx: &egui::Context) -> f32 {
    ctx.fonts(|fonts| {
        fonts
            .layout_no_wrap(
                "For you".to_owned(),
                egui::FontId::new(FONT_HEADING, egui::FontFamily::Name("Signika".into())),
                Color32::PLACEHOLDER,
            )
            .size()
            .y
    })
}

pub(in crate::app::ui) fn feed_layout(ctx: &egui::Context, app: &FeedlessApp) -> FeedLayout {
    let available = ctx.available_rect();
    let content = content_rect(available, ctx);
    let inner_width = (content.width()
        - egui::style::ScrollStyle::solid().allocated_width()
        - 2.0 * FEED_PADDING)
        .max(0.0);
    let (columns, width) = grid_layout(inner_width);
    let card = VIDEO_CARD_METRICS.height(ctx, width);
    let pitch = card + CARD_GAP;
    let heading = heading_height(ctx);
    // the feed reserves the history shelf row and both headings above the grid,
    // the full-page history only its heading.
    let prefix = if app.watch_history_open {
        FEED_PADDING + heading + FEED_HEADING_GAP
    } else if app.history_videos().is_empty() {
        FEED_PADDING + heading + CARD_GAP
    } else {
        FEED_PADDING + heading + CARD_GAP + card + FEED_HEADING_GAP + heading + CARD_GAP
    };
    FeedLayout {
        available,
        content,
        inner_width,
        columns,
        width,
        pitch,
        prefix,
    }
}

/// rects of the opaque solid scrollbars the last frame painted.
pub(in crate::app::ui) fn scroll_bars(
    output: &egui::FullOutput,
    ctx: &egui::Context,
) -> Vec<egui::Rect> {
    let style = egui::style::ScrollStyle::solid();
    settings_rect_shapes(output)
        .into_iter()
        .filter(|shape| {
            shape.fill == ctx.style().visuals.extreme_bg_color
                && (shape.rect.width() - style.bar_width).abs() < 0.1
        })
        .map(|shape| shape.rect)
        .collect()
}

pub(in crate::app::ui) fn scroll_bar(
    output: &egui::FullOutput,
    ctx: &egui::Context,
    pick: impl Fn(egui::Rect) -> bool,
) -> egui::Rect {
    scroll_bars(output, ctx)
        .into_iter()
        .find(|bar| pick(*bar))
        .expect("solid scrollbar")
}

/// painted handle inside `bar`; shorter than the bar while the content
/// overflows.
pub(in crate::app::ui) fn scroll_handle(
    output: &egui::FullOutput,
    ctx: &egui::Context,
    bar: egui::Rect,
) -> egui::Rect {
    let widgets = &ctx.style().visuals.widgets;
    settings_rect_shapes(output)
        .into_iter()
        .find(|shape| {
            [widgets.inactive, widgets.hovered, widgets.active]
                .iter()
                .any(|visuals| shape.fill == visuals.bg_fill)
                && (shape.rect.width() - bar.width()).abs() < 0.1
                && bar.contains_rect(shape.rect)
        })
        .expect("scrollbar handle")
        .rect
}

/// rects of the watched bars the last frame painted.
pub(in crate::app::ui) fn watched_bars(output: &egui::FullOutput) -> Vec<egui::Rect> {
    settings_rect_shapes(output)
        .into_iter()
        .filter(|shape| shape.fill == Color32::RED)
        .map(|shape| shape.rect)
        .collect()
}

pub(in crate::app::ui) fn synthetic_path(name: &str) -> PathBuf {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "feedless-yt-{name}-{}-{timestamp}.json",
        std::process::id()
    ))
}

/// native playback state showing `video`, with no resolved media yet.
pub(in crate::app::ui) fn playing_state(video: Video) -> PlaybackState {
    let mut state = PlaybackState::default();
    state.video = Some(video);
    state
}

pub(in crate::app::ui) fn synthetic_video(title: &str) -> Video {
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

pub(in crate::app::ui) fn settings_app(ctx: &egui::Context, count: usize) -> FeedlessApp {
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
        app.services.cookie_checker = Some(Arc::new(|_| {
            Err(crate::cookies::bridge::Failure::Disconnected)
        }));
        app.preferences.cookie_setup_completed = true;
    }
    app.open_settings(ctx);
    app
}

pub(in crate::app::ui) fn apply_theme(ctx: &egui::Context) {
    configure_ui(ctx);
    crate::design::theme::apply_theme(ctx, Theme::default());
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
}

/// post-setup fixture: the first-run cookie modal would otherwise
/// (correctly) disable the header/page these tests drive directly.
pub(in crate::app::ui) fn completed_setup(app: &mut FeedlessApp) {
    app.preferences.cookie_setup_completed = true;
}

pub(in crate::app::ui) fn scrolling_app(count: usize) -> FeedlessApp {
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

pub(in crate::app::ui) struct FeedFrame {
    pub(in crate::app::ui) output: egui::FullOutput,
    pub(in crate::app::ui) layout: FeedLayout,
    pub(in crate::app::ui) cards: Vec<(String, FeedCard)>,
    /// scroll offset the observed frame ended with.
    pub(in crate::app::ui) offset: f32,
}

impl FeedFrame {
    pub(in crate::app::ui) fn card(&self, video_id: &str) -> Option<FeedCard> {
        self.cards
            .iter()
            .find(|(id, _)| id == video_id)
            .map(|(_, card)| *card)
    }

    pub(in crate::app::ui) fn video_ids(&self) -> Vec<&str> {
        self.cards
            .iter()
            .map(|(video_id, _)| video_id.as_str())
            .collect()
    }
}

/// the feed's scroll area id, built from the same literals `feed_grid` uses.
fn feed_scroll_id(ui: &egui::Ui) -> egui::Id {
    ui.make_persistent_id(egui::Id::new("feed"))
        .with(egui::Id::new("scroll_area"))
}

fn feed_pass(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    offset: Option<f32>,
    events: Vec<egui::Event>,
    reached: &mut Option<f32>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| {
            app.header(ctx);
            let frame = egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                let scroll_id = feed_scroll_id(ui);
                if let Some(offset) = offset {
                    let mut state =
                        egui::scroll_area::State::load(ctx, scroll_id).unwrap_or_default();
                    state.offset.y = offset;
                    state.store(ctx, scroll_id);
                }
                app.feed_view(ui, ctx);
                *reached =
                    egui::scroll_area::State::load(ctx, scroll_id).map(|state| state.offset.y);
            });
        },
    )
}

pub(in crate::app::ui) fn feed_frame(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    offset: Option<f32>,
    events: Vec<egui::Event>,
) -> FeedFrame {
    let mut reached = None;
    let output = feed_pass(ctx, app, size, offset, events, &mut reached);
    // egui keeps two passes of widget rects and `read_response` reports the older
    // one, while hit-testing needs the newer one to keep them; replaying the
    // frame without its events leaves the observed pass in the slot reads use.
    let _ = feed_pass(ctx, app, size, offset, vec![], &mut None);
    FeedFrame {
        output,
        layout: feed_layout(ctx, app),
        cards: feed_cards(ctx, app),
        offset: reached.unwrap_or_default(),
    }
}

pub(in crate::app::ui) fn assert_near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.1, "{actual} != {expected}");
}

pub(in crate::app::ui) fn hover_frame<R>(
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

pub(in crate::app::ui) fn header_logo_shape<'a>(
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

pub(in crate::app::ui) fn header_input(width: f32, events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(width, 760.0),
        )),
        events,
        ..Default::default()
    }
}

pub(in crate::app::ui) fn find_text<'a>(
    output: &'a egui::FullOutput,
    label: &str,
) -> Option<&'a egui::epaint::TextShape> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
        _ => None,
    })
}

pub(in crate::app::ui) fn header_text<'a>(
    output: &'a egui::FullOutput,
    label: &str,
) -> &'a egui::epaint::TextShape {
    find_text(output, label).unwrap_or_else(|| panic!("missing text {label}"))
}

pub(in crate::app::ui) fn count_text(output: &egui::FullOutput, label: &str) -> usize {
    output
        .shapes
        .iter()
        .filter(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
        })
        .count()
}

fn settings_pass(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    time: f64,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let output = ctx.run(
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
                && super::super::super::feed_shortcuts_enabled(app.screen, app.modal_visible())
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
    );
    output
}

pub(in crate::app::ui) fn settings_frame_at(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    time: f64,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let output = settings_pass(ctx, app, size, time, events);
    // egui keeps two passes of widget rects and `read_response` reports the older
    // one, while hit-testing needs the newer one to keep them; replaying the
    // frame without its events (and without advancing time) leaves the observed
    // pass in the slot reads use.
    let _ = settings_pass(ctx, app, size, time, vec![]);
    output
}

pub(in crate::app::ui) fn settings_frame(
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

pub(in crate::app::ui) fn settings_content_rect(ctx: &egui::Context) -> egui::Rect {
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

pub(in crate::app::ui) fn settings_click(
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

pub(in crate::app::ui) fn has_text(output: &egui::FullOutput, label: &str) -> bool {
    find_text(output, label).is_some()
}

pub(in crate::app::ui) fn key_press(key: egui::Key) -> Vec<egui::Event> {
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

pub(in crate::app::ui) fn settings_rect_shapes(
    output: &egui::FullOutput,
) -> Vec<&egui::epaint::RectShape> {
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
