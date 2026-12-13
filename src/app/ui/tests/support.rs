pub(in crate::app::ui) use super::super::super::{
    ActiveJob, Event, FeedOwnerHandle, FeedlessApp, LogoutOutcome, Screen, HEADER_HEIGHT,
};
pub(in crate::app::ui) use super::super::{
    alert, brand, card_text_job, grid_layout, primary_button, profile_menu_button,
    secondary_button, video_card, ProfileMenuAction, VideoCardMetrics, CARD_GAP, FEED_HEADING_GAP,
    FEED_PADDING, TITLE_CARD_GAP, VIDEO_CARD_METRICS,
};
pub(in crate::app::ui) use crate::app::format::{initials, video_details};
pub(in crate::app::ui) use crate::data::model::{Profile, Subscription, Video, WatchProgress};
pub(in crate::app::ui) use crate::data::preferences::Preferences;
pub(in crate::app::ui) use crate::design::images;
pub(in crate::app::ui) use crate::design::theme::{configure_ui, Theme};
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
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::atomic::Ordering,
    sync::mpsc,
};

pub(in crate::app::ui) const VIOLET: Color32 = Color32::from_rgb(180, 78, 255);

pub(in crate::app::ui) struct CardRecord {
    pub(in crate::app::ui) video_id: String,
    pub(in crate::app::ui) id: egui::Id,
    pub(in crate::app::ui) rect: egui::Rect,
    pub(in crate::app::ui) visible: bool,
    pub(in crate::app::ui) clicked: bool,
}

#[derive(Default)]
pub(in crate::app::ui) struct FeedFrame {
    pub(in crate::app::ui) cards: Vec<CardRecord>,
    pub(in crate::app::ui) progress_bars: Vec<(String, egui::Rect, f32, egui::Rounding)>,
    pub(in crate::app::ui) show_all_button: Option<egui::Rect>,
    pub(in crate::app::ui) rows: std::ops::Range<usize>,
    pub(in crate::app::ui) columns: usize,
    pub(in crate::app::ui) width: f32,
    pub(in crate::app::ui) prefix: f32,
    pub(in crate::app::ui) available: Option<egui::Rect>,
    pub(in crate::app::ui) inner_width: f32,
    pub(in crate::app::ui) scrollbar: Option<egui::Rect>,
    pub(in crate::app::ui) grid_id: Option<egui::Id>,
    pub(in crate::app::ui) scroll: Option<(egui::Id, f32, Vec2, egui::Rect)>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::app::ui) struct ResponseRecord {
    pub(in crate::app::ui) id: egui::Id,
    pub(in crate::app::ui) rect: egui::Rect,
    pub(in crate::app::ui) clip: egui::Rect,
    pub(in crate::app::ui) enabled: bool,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::app::ui) struct SettingsScrollRecord {
    pub(in crate::app::ui) id: egui::Id,
    pub(in crate::app::ui) offset: Vec2,
    pub(in crate::app::ui) content_size: Vec2,
    pub(in crate::app::ui) inner: egui::Rect,
    pub(in crate::app::ui) bar: ResponseRecord,
    pub(in crate::app::ui) restored_scroll: egui::style::ScrollStyle,
}

#[derive(Default)]
pub(in crate::app::ui) struct SettingsFrame {
    pub(in crate::app::ui) close: Option<ResponseRecord>,
    #[cfg(windows)]
    pub(in crate::app::ui) cookie_refresh: Option<ResponseRecord>,
    pub(in crate::app::ui) channels: HashMap<String, ResponseRecord>,
    pub(in crate::app::ui) themes: HashMap<Theme, ResponseRecord>,
    pub(in crate::app::ui) discord_toggle: Option<ResponseRecord>,
    pub(in crate::app::ui) scrolls: HashMap<bool, SettingsScrollRecord>,
    #[cfg(not(windows))]
    pub(in crate::app::ui) final_input: Option<ResponseRecord>,
}

thread_local! {
    pub(in crate::app::ui) static FEED_FRAME: std::cell::RefCell<Option<FeedFrame>> = const { std::cell::RefCell::new(None) };
    pub(in crate::app::ui) static SETTINGS_FRAME: std::cell::RefCell<SettingsFrame> = std::cell::RefCell::new(SettingsFrame::default());
}

pub(in crate::app::ui) fn reset_settings_records() {
    SETTINGS_FRAME.with_borrow_mut(|frame| *frame = SettingsFrame::default());
}

#[cfg(windows)]
pub(in crate::app::ui) fn record_cookie_refresh(response: &egui::Response, clip: egui::Rect) {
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
pub(in crate::app::ui) fn cookie_refresh_record() -> ResponseRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.cookie_refresh.expect("cookie refresh response"))
}

pub(in crate::app::ui) fn record_close(response: &egui::Response, clip: egui::Rect) {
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
pub(in crate::app::ui) fn record_settings_input(response: &egui::Response, clip: egui::Rect) {
    SETTINGS_FRAME.with_borrow_mut(|frame| {
        frame.final_input = Some(ResponseRecord {
            id: response.id,
            rect: response.interact_rect,
            clip,
            enabled: response.enabled(),
        });
    });
}

pub(in crate::app::ui) fn record_settings_scroll(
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

pub(in crate::app::ui) fn settings_scroll(selected: bool) -> SettingsScrollRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.scrolls[&selected])
}

pub(in crate::app::ui) fn settings_close() -> ResponseRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.close.expect("settings close response"))
}

pub(in crate::app::ui) fn record_channel(
    channel_id: &str,
    response: &egui::Response,
    clip: egui::Rect,
) {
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

pub(in crate::app::ui) fn record_theme(theme: Theme, response: &egui::Response, clip: egui::Rect) {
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

pub(in crate::app::ui) fn settings_channel(channel_id: &str) -> ResponseRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.channels[channel_id])
}

pub(in crate::app::ui) fn settings_theme(theme: Theme) -> ResponseRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.themes[&theme])
}

pub(in crate::app::ui) fn record_discord_toggle(response: &egui::Response, clip: egui::Rect) {
    SETTINGS_FRAME.with_borrow_mut(|frame| {
        frame.discord_toggle = Some(ResponseRecord {
            id: response.id,
            rect: response.rect,
            clip,
            enabled: response.enabled(),
        });
    });
}

pub(in crate::app::ui) fn settings_discord_toggle() -> ResponseRecord {
    SETTINGS_FRAME.with_borrow(|frame| frame.discord_toggle.expect("discord toggle response"))
}

pub(in crate::app::ui) fn record_card(video: &Video, response: &egui::Response, clip: egui::Rect) {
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

pub(in crate::app::ui) fn record_show_all_button(rect: egui::Rect) {
    FEED_FRAME.with_borrow_mut(|frame| {
        if let Some(frame) = frame {
            frame.show_all_button = Some(rect);
        }
    });
}

pub(in crate::app::ui) fn record_progress_bar(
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

pub(in crate::app::ui) fn record_rows(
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

pub(in crate::app::ui) fn record_scroll(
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
        app.cookie_checker = Some(Arc::new(|_| {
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

pub(in crate::app::ui) fn feed_frame(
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
            let frame = egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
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

pub(in crate::app::ui) fn header_text<'a>(
    output: &'a egui::FullOutput,
    label: &str,
) -> &'a egui::epaint::TextShape {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing text {label}"))
}

pub(in crate::app::ui) fn settings_frame_at(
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
    )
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
    output.shapes.iter().any(|shape| {
        matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.job.text == label
        )
    })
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
