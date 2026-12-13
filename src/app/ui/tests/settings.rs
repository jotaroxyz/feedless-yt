use super::support::*;

// the remembered session is one process-wide cache file, so the tests that
// store/forget it must not interleave (removing this needs an injection seam
// outside this file).
#[cfg(windows)]
static COOKIE_CACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// settle-loop budget: one popup frame per pass (1/60 s of egui time, so a full
/// budget covers the fade) within a wall-clock ceiling for the worker hand-off.
#[cfg(windows)]
const SETTLE_FRAMES: usize = 200;
#[cfg(windows)]
const SETTLE_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

/// grind a settle loop until `pass` reports the awaited worker state landed, or
/// until it rendered `SETTLE_FRAMES` passes and `SETTLE_BUDGET` is spent; passes
/// yield instead of sleeping a fixed span.
#[cfg(windows)]
fn settle(mut pass: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + SETTLE_BUDGET;
    let mut passes = 0;
    loop {
        passes += 1;
        if pass() {
            return;
        }
        if passes >= SETTLE_FRAMES && std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::yield_now();
    }
}

#[cfg(windows)]
const SYNTHETIC_COOKIES: &[u8] =
    b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n";

#[cfg(windows)]
fn cookie_check_failed(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, crate::cookies::bridge::Failure> {
    Err(crate::cookies::bridge::Failure::Disconnected)
}

#[cfg(windows)]
fn cookie_check_ok(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, crate::cookies::bridge::Failure> {
    Ok(SYNTHETIC_COOKIES.to_vec())
}

#[cfg(windows)]
fn cookie_refresh_none(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
    Ok(None)
}

#[cfg(windows)]
fn cookie_refresh_snapshot(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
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
    let point =
        header_text(&owned, label).pos + header_text(&owned, label).galley.rect.center().to_vec2();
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
        let owner = CancelToken::new();
        let cancellation = owner.shared();
        app.feed_cancel = Some(owner);
        let size = Vec2::new(760.0, 624.0);
        settings_frame(&ctx, &mut app, size, vec![]);
        let center = settings_theme(&ctx, Theme::LightTeal).rect.center();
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
        let id = settings_theme(&ctx, Theme::DarkAmber).id;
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
            let id = settings_theme(&ctx, theme).id;
            ctx.memory_mut(|memory| memory.request_focus(id));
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
            if ctx.memory(|memory| memory.focused()) == Some(settings_theme(&ctx, theme).id) {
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
    let center = settings_theme(&ctx, Theme::DarkViolet).rect.center();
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
            crate::design::theme::apply_theme(&ctx, theme);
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
                let rect = settings_theme(&ctx, option).rect;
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
                    let row = settings_channel(&ctx, channel_id).rect;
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
        settings_click(&ctx, &mut app, settings_theme(&ctx, theme).rect.center());
        assert_eq!(app.preferences.theme, theme);
        assert!(app.settings_open);
        assert!(app.preference_error.is_none());
        let hovered = settings_channel(&ctx, "channel-0");
        let focused = settings_channel(&ctx, "channel-1");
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
            let row = settings_channel(&ctx, channel).rect;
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
            ctx.style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            let bounds = settings_content_rect(&ctx);
            assert!(
                (bounds.center().to_vec2() - size * 0.5).abs().max_elem() * ctx.pixels_per_point()
                    <= 0.51,
                "popup centering at {scale}: {bounds:?}"
            );
            let title = header_text(&output, "Settings");
            let title_rect = title.galley.rect.translate(title.pos.to_vec2());
            assert!(
                (title_rect.center().x - bounds.center().x).abs() * ctx.pixels_per_point() <= 0.51,
                "title layout must center within half a physical pixel: {scale} {count}"
            );
            assert!(bounds.contains_rect(title_rect));
            assert!(title_rect.right() <= settings_close(&ctx).rect.left());
            for label in [
                "Selected channels · click to remove",
                "Available channels · click to add",
            ] {
                let text = header_text(&output, label);
                assert!(text.pos.x >= bounds.left());
                assert!(text.pos.x + text.galley.size().x <= bounds.right());
            }
            for channel_id in ["channel-0", "channel-1"].into_iter().take(count.min(2)) {
                let row = settings_channel(&ctx, channel_id).rect;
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
            assert!(bounds.contains_rect(settings_close(&ctx).rect));
            for theme in Theme::ALL {
                for attempt in 0..40 {
                    let swatch = settings_theme(&ctx, theme);
                    if fully_visible(&swatch) {
                        break;
                    }
                    assert!(
                        attempt < 39,
                        "unreachable swatch: {scale} {count} {theme:?} {:?} clipped {:?} bounds {bounds:?}",
                        swatch.rect,
                        swatch.interact_rect
                    );
                    let delta = if swatch.rect.top() < swatch.interact_rect.top() {
                        30.0
                    } else {
                        -30.0
                    };
                    settings_frame(&ctx, &mut app, size, scroll(delta));
                    settings_frame(&ctx, &mut app, size, vec![]);
                }
                let swatch = settings_theme(&ctx, theme);
                assert!(fully_visible(&swatch));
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
                // a freshly focused swatch eases into view over a few frames, so render until it
                // is; every tab stop in between still needs one frame for the scroll offset.
                let focused_theme = Theme::ALL.into_iter().find(|theme| {
                    ctx.memory(|memory| memory.focused()) == Some(settings_theme(&ctx, *theme).id)
                });
                let mut in_view = focused_theme.is_none();
                for _ in 0..focused_theme.map_or(1, |_| 20) {
                    output = settings_frame(&ctx, &mut app, size, vec![]);
                    in_view = focused_theme
                        .is_none_or(|theme| fully_visible(&settings_theme(&ctx, theme)));
                    if in_view {
                        break;
                    }
                }
                assert!(
                    in_view,
                    "focused swatch never came into view: {scale} {count} {focused_theme:?}"
                );
                for theme in Theme::ALL {
                    let swatch = settings_theme(&ctx, theme);
                    if ctx.memory(|memory| memory.focused()) == Some(swatch.id) {
                        let rect = swatch.rect;
                        let center = rect.center();
                        assert!(fully_visible(&swatch));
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
                Some(settings_close(&ctx).id)
            );
            assert!(fully_visible(&settings_close(&ctx)));
            settings_frame(&ctx, &mut app, size, key_press(egui::Key::Enter));
            assert!(!app.settings_open);
            assert!(app.pending_feed_refresh);
            fs::remove_dir_all(directory).unwrap();
        }
    }
}

#[test]
fn settings_close_is_plain_right_aligned_and_accessible_by_pointer_enter_and_space() {
    for theme in [Theme::LightViolet, Theme::DarkViolet] {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            crate::design::theme::apply_theme(&ctx, theme);
            let mut app = settings_app(&ctx, 2);
            let size = Vec2::new(760.0, 624.0);
            let idle = settings_frame(&ctx, &mut app, size, vec![]);
            let close = settings_close(&ctx);
            assert_eq!(close.rect.size(), Vec2::splat(32.0));
            assert_near(close.rect.right(), settings_content_rect(&ctx).right());
            assert!(fully_visible(&close));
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
    let refresh = app.feed_cancel.as_ref().unwrap().shared();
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
    let close = settings_close(&ctx);
    let row = settings_channel(&ctx, "channel-1");
    let swatch = settings_theme(&ctx, Theme::LightTeal);
    for control in [&close, &row, &swatch] {
        assert!(
            !control.enabled(),
            "closing control remains enabled: {control:?}"
        );
    }
    let feed_before = feed_cards(&ctx, &app);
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
            assert!(app.playing().is_none());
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
        assert_eq!(settings_channel(&ctx, "channel-1").rect, row.rect);
        assert_eq!(settings_theme(&ctx, Theme::LightTeal).rect, swatch.rect);
        assert_eq!(feed_cards(&ctx, &app), feed_before);
    }
    time += 0.004;
    settings_frame_at(&ctx, &mut app, size, time, key_press(egui::Key::F5));
    assert!(app.owns_feed(&refresh));
    assert!(!feed_cards(&ctx, &app).is_empty());
    assert!(app.playing().is_none());
    assert!(app.error.is_none());
    let closed = settings_frame_at(&ctx, &mut app, size, 0.6, vec![]);
    assert_eq!(app.settings_visibility, 0.0);
    assert!(!app.settings_visible());
    assert!(!has_text(&closed, "Settings"));
    assert!(!has_text(&closed, "Selected channels · click to remove"));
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
        // the cookie combo's own id is egui's auto id; the trailing file input
        // carries a literal one, so pin the popup's content fit through it.
        #[cfg(not(windows))]
        {
            app.preferences.cookies =
                crate::data::preferences::CookieSource::File(synthetic_path("cookies"));
        }
        let frame = super::settings_window_frame(&ctx.style());
        assert_eq!(frame.inner_margin, ctx.style().spacing.window_margin * 3.0);
        let tall = Vec2::new(1100.0, 1000.0);
        let mut normal_height = None;
        for mode in 0..3 {
            #[cfg(windows)]
            {
                app.cookies.status = [
                    super::CookieStatus::Connected,
                    super::CookieStatus::NotConnected,
                    super::CookieStatus::Checking,
                ][mode];
                app.cookies.check_error = None;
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
                        let input = control(&ctx, egui::Id::new("cookies_file"));
                        assert!(fully_visible(&input));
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
#[test]
fn first_run_cookie_popup_blocks_until_the_browser_is_connected() {
    let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
    let _ = crate::cookies::cache::forget();
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let directory = synthetic_path("cookie-popup").with_extension("");
    let state = directory.join("state.json");
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp {
        screen: Screen::Feed,
        state_path: Some(state.clone()),
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(app.cookie_popup_open());
    let mut output = popup_frame(&ctx, &mut app, size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut app, size, vec![]);
        app.cookies.status == super::CookieStatus::NotConnected
    });
    assert!(has_text(&output, "Connect your browser"));
    assert!(output_contains(&output, "Load unpacked"));
    assert!(
        has_text(&output, "Not connected"),
        "probe should have failed"
    );
    let output = popup_click_label(&ctx, &mut app, size, &output, "Continue");
    assert!(!app.preferences.cookie_setup_completed);
    assert!(has_text(&output, "Connect your browser"));
    app.services.cookie_checker = Some(Arc::new(cookie_check_ok));
    let _checked = popup_click_label(&ctx, &mut app, size, &output, "Check connection");
    settle(|| {
        let _ = popup_frame(&ctx, &mut app, size, vec![]);
        app.cookies.status == super::CookieStatus::Connected
    });
    assert_eq!(app.cookies.status, super::CookieStatus::Connected);
    let output = popup_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Connected"));
    let _ = popup_click_label(&ctx, &mut app, size, &output, "Continue");
    assert!(app.preferences.cookie_setup_completed);
    assert!(!app.cookie_popup_open());
    let saved = load_preferences(&Some(state)).unwrap();
    assert!(saved.cookie_setup_completed);
    assert_eq!(
        saved.cookies,
        crate::data::preferences::CookieSource::ConnectedBrowser
    );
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
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            cookie_refresher: Some(Arc::new(cookie_refresh_none)),
            ..Default::default()
        },
        ..Default::default()
    };
    app.preferences.cookie_setup_completed = true;
    let _ = crate::cookies::cache::forget();
    // browser not running: silent no-op, status and cache untouched.
    app.start_cookie_refresh(&ctx);
    settle(|| {
        app.poll_cookie_refresh();
        app.cookies.refresh.is_none()
    });
    assert!(app.cookies.refresh.is_none());
    assert_eq!(app.cookies.status, super::CookieStatus::Unknown);
    assert!(crate::cookies::cache::load(None).is_none());
    // browser running: snapshot replaces the cache, still silently.
    app.services.cookie_refresher = Some(Arc::new(cookie_refresh_snapshot));
    app.start_cookie_refresh(&ctx);
    settle(|| {
        app.poll_cookie_refresh();
        app.cookies.refresh.is_none()
    });
    assert!(app.cookies.refresh.is_none());
    assert_eq!(app.cookies.status, super::CookieStatus::Unknown);
    let cached = crate::cookies::cache::load(None).unwrap();
    assert!(String::from_utf8_lossy(&cached).contains("SAPISID"));
    // cleanup: leave no remembered session behind for other tests.
    assert!(crate::cookies::cache::forget().is_ok());
}

#[cfg(windows)]
#[test]
fn saved_session_counts_as_connected_when_the_live_probe_fails() {
    let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let _ = crate::cookies::cache::forget();
    assert!(crate::cookies::cache::store(SYNTHETIC_COOKIES, None).is_ok());
    assert!(crate::cookies::cache::has_valid(None));
    let size = Vec2::new(1100.0, 1000.0);
    // Settings: indicator shows the saved session in green.
    let mut app = settings_app(&ctx, 2);
    app.services.cookie_checker = Some(Arc::new(cookie_check_failed));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Connection via saved session"));
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.fill == Color32::from_rgb(46, 158, 98)
    )));
    assert!(!has_text(&output, "Not connected"));
    // Reload validates the cache and skips the live probe entirely.
    app.cookies.status = super::CookieStatus::Unknown;
    app.reload_cookie_status(&ctx);
    assert_eq!(app.cookies.status, super::CookieStatus::SavedSession);
    assert!(app.cookies.check.is_none());
    assert!(app.cookies.check_error.is_none());
    // Forgetting the cache makes the same Reload probe live (and fail).
    assert!(crate::cookies::cache::forget().is_ok());
    assert!(!crate::cookies::cache::has_valid(None));
    app.cookies.status = super::CookieStatus::Unknown;
    app.reload_cookie_status(&ctx);
    assert_eq!(app.cookies.status, super::CookieStatus::Checking);
    settle(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, super::CookieStatus::NotConnected);
    // Popup: first-run live probe fails, but a saved session still
    // allows Continue there.
    assert!(crate::cookies::cache::store(SYNTHETIC_COOKIES, None).is_ok());
    let popup_size = Vec2::new(760.0, 560.0);
    let mut popup_app = FeedlessApp {
        screen: Screen::Feed,
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
        popup_app.cookies.status == super::CookieStatus::SavedSession
    });
    assert_eq!(popup_app.cookies.status, super::CookieStatus::SavedSession);
    assert!(has_text(&output, "Connection via saved session"));
    let _ = popup_click_label(&ctx, &mut popup_app, popup_size, &output, "Continue");
    assert!(popup_app.preferences.cookie_setup_completed);
    assert!(!popup_app.cookie_popup_open());
    assert!(crate::cookies::cache::forget().is_ok());
}

#[cfg(windows)]
#[test]
fn settings_cookies_show_only_status_and_reconnect() {
    let _cache_guard = COOKIE_CACHE_LOCK.lock().unwrap();
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let _ = crate::cookies::cache::forget();
    let mut app = settings_app(&ctx, 2);
    app.cookies.status = super::CookieStatus::Connected;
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
    app.cookies.status = super::CookieStatus::NotConnected;
    app.cookies.check_error = Some("synthetic detail".into());
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Not connected"));
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.stroke.color == ctx.style().visuals.error_fg_color
    )));
    assert!(output_contains(&output, "synthetic detail"));
    // the refresh icon beside the heading re-runs the probe.
    let refresh = cookie_refresh(&ctx);
    assert_eq!(refresh.rect.size(), Vec2::splat(24.0));
    assert!(fully_visible(&refresh));
    settings_click(&ctx, &mut app, refresh.rect.center());
    assert_eq!(app.cookies.status, super::CookieStatus::Checking);
    let _ = settings_frame(&ctx, &mut app, size, vec![]);
    // Re-connect opens the connection popup instead of running setup directly.
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    let text = header_text(&output, "Re-connect browser");
    let point = text.pos + text.galley.rect.center().to_vec2();
    settings_click(&ctx, &mut app, point);
    assert!(app.cookies.popup_forced);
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
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    let _ = crate::cookies::cache::forget();
    app.preferences.cookie_setup_completed = true;
    app.cookies.popup_forced = true;
    assert!(app.cookie_popup_open());
    let mut output = popup_frame(&ctx, &mut app, size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut app, size, vec![]);
        matches!(
            app.cookies.status,
            super::CookieStatus::NotConnected | super::CookieStatus::SavedSession
        )
    });
    assert!(has_text(&output, "Connect your browser"));
    let _ = popup_click_label(&ctx, &mut app, size, &output, "Close");
    assert!(!app.cookies.popup_forced);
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
    app.playback = Some(playing_state(synthetic_video("playing")));
    app.cookies.status = super::CookieStatus::NotConnected;
    app.cookies.popup_forced = true;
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
    assert!(app.playing().is_some(), "popup must not close the player");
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
        let output = settings_frame(&ctx, &mut app, size, vec![]);
        let bounds = settings_content_rect(&ctx);
        for selected in [true, false] {
            // each channel list reserves its own opaque solid gutter.
            let bar = scroll_bar(&output, &ctx, |bar| {
                (bar.center().x < bounds.center().x) == selected
            });
            assert_near(bar.width(), solid.bar_width);
            assert_near(bar.height(), 240.0);
            for index in (usize::from(!selected)..count).step_by(2) {
                // rows span the list without an inset on the bar side.
                let row = settings_channel(&ctx, &format!("channel-{index}"));
                assert_near(row.rect.right(), bar.left() - solid.bar_inner_margin);
            }
            if count == 100 {
                // an overflowing list paints a handle shorter than its bar.
                assert!(scroll_handle(&output, &ctx, bar).height() < bar.height());
            }
        }
        assert_eq!(ctx.style().spacing.scroll, original);
        if count == 100 {
            let left = settings_channel(&ctx, "channel-0").rect;
            let right = settings_channel(&ctx, "channel-1").rect;
            settings_frame(
                &ctx,
                &mut app,
                size,
                vec![
                    egui::Event::PointerMoved(left.center()),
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
            assert!(settings_channel(&ctx, "channel-0").rect.top() < left.top());
            assert_eq!(settings_channel(&ctx, "channel-1").rect, right);
            let before = settings_channel(&ctx, "channel-1").rect;
            let bar = scroll_bar(&output, &ctx, |bar| bar.center().x > bounds.center().x);
            let point = bar.center_bottom() - Vec2::new(0.0, 4.0);
            settings_click(&ctx, &mut app, point);
            settings_frame(&ctx, &mut app, size, vec![]);
            assert!(settings_channel(&ctx, "channel-1").rect.top() < before.top());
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
            let close = settings_close(&ctx);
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
                let row = settings_channel(&ctx, &format!("channel-{index}")).rect;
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
                let left = settings_channel(&ctx, "channel-0").rect.center();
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
                assert_eq!(settings_close(&ctx).rect, close.rect);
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
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    let feed = feed_cards(&ctx, &app);
    assert!(!feed.is_empty());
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
    let viewport = feed_layout(&ctx, &app).viewport();
    let background = feed
        .iter()
        .map(|(_, card)| egui::pos2(card.rect.left() + 32.0, card.rect.center().y))
        .find(|pos| viewport.contains(*pos) && !popup.contains(*pos))
        .expect("visible feed card outside the popup");
    assert!(!popup.contains(background));
    settings_click(&ctx, &mut app, background);
    // the page behind the modal keeps painting but receives no input.
    assert!(feed.iter().any(|(_, card)| card.rect.contains(background)));
    assert_eq!(feed_cards(&ctx, &app), feed);
    assert_eq!(app.error.as_deref(), Some("modal error"));
    assert!(app.playing().is_none());
    settings_click(
        &ctx,
        &mut app,
        egui::pos2(size.x - 29.0, HEADER_HEIGHT / 2.0),
    );
    assert!(!app.profile_open);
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
    assert_eq!(feed_cards(&ctx, &app), feed);
    let mut reached = HashSet::new();
    for _ in 0..20 {
        settings_frame(&ctx, &mut app, size, key_press(egui::Key::Tab));
        if let Some(id) = ctx.memory(|memory| memory.focused()) {
            assert!(!feed.iter().any(|(video_id, _)| id == card_id(video_id)));
            for theme in Theme::ALL {
                if id == settings_theme(&ctx, theme).id {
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
    let toggle = settings_discord_toggle(&ctx);
    assert!(toggle.rect.center().x > size.x / 2.0);
    assert!(toggle.rect.left() >= available.pos.x - 1.0);
    assert!(toggle.rect.top() > available.pos.y);
    assert!(!app.preferences.discord_presence);
    settings_click(&ctx, &mut app, settings_discord_toggle(&ctx).rect.center());
    assert!(app.preferences.discord_presence);
    assert!(
        load_preferences(&Some(path.clone()))
            .unwrap()
            .discord_presence
    );
    settings_click(&ctx, &mut app, settings_discord_toggle(&ctx).rect.center());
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
    let owner = CancelToken::new();
    let cancelled = owner.shared();
    app.feed_cancel = Some(owner);
    app.active_job = Some(ActiveJob::Feed);
    app.videos.push(synthetic_video("old feed"));
    let original = app.selected_channels.clone();
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Apply selection"));
    let row = settings_channel(&ctx, "channel-1").rect;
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
    let row = settings_channel(&ctx, "channel-1").rect;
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
    settings_click(&ctx, &mut app, settings_close(&ctx).rect.center());
    assert!(!app.settings_open);
    assert_eq!(app.active_job, Some(ActiveJob::Feed));
    let refresh = app.feed_cancel.as_ref().unwrap().shared();
    // invalid synthetic channel IDs prevent real requests; do not poll the worker.
    settings_click(&ctx, &mut app, settings_close(&ctx).rect.center());
    assert!(app.owns_feed(&refresh));
    assert!(!refresh.load(Ordering::Relaxed));
    app.open_settings(&ctx);
    for _ in 0..20 {
        settings_frame(&ctx, &mut app, size, vec![]);
    }
    settings_click(
        &ctx,
        &mut app,
        settings_channel(&ctx, "channel-0").rect.center(),
    );
    assert!(refresh.load(Ordering::Relaxed));
    assert!(app.selected_channels.is_empty());
    assert!(!app.busy());
    assert!(load_state(&Some(path.clone()))
        .unwrap()
        .selected_channels
        .is_empty());
    settings_click(&ctx, &mut app, settings_close(&ctx).rect.center());
    assert!(!app.settings_open);
    assert!(!app.busy());
    assert!(app.notice.as_deref().unwrap().contains("Choose channels"));
    app.notice = None;
    app.open_settings(&ctx);
    for _ in 0..20 {
        settings_frame(&ctx, &mut app, size, vec![]);
    }
    settings_click(&ctx, &mut app, settings_close(&ctx).rect.center());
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
        let row = settings_channel(&ctx, &format!("channel-{index}")).rect;
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect) if rect.fill_texture_id == *texture_id && row.contains_rect(rect.rect) && rect.rounding == egui::Rounding::same(16.0)
        )));
    }
    let id = settings_channel(&ctx, "channel-1").id;
    ctx.memory_mut(|memory| memory.request_focus(id));
    let focused = settings_frame(&ctx, &mut app, size, vec![]);
    let row = settings_channel(&ctx, "channel-1");
    assert_eq!(row.id, id);
    assert!(fully_visible(&row));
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
    let channels = app.subscriptions.len();
    let focused_channel = move |ctx: &egui::Context| -> Option<usize> {
        let focused = ctx.memory(|memory| memory.focused())?;
        (0..channels).find(|index| {
            focused == egui::Id::new(("settings_channel", format!("channel-{index}")))
        })
    };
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
        if let Some(index) = focused_channel(&ctx) {
            reached.insert(index);
            let response = settings_channel(&ctx, &format!("channel-{index}"));
            let row = response.rect;
            assert!(fully_visible(&response));
            assert!(row.top() >= HEADER_HEIGHT);
            assert!(row.bottom() <= size.y);
            if reached.len() == channels {
                break;
            }
        }
    }
    assert_eq!(reached.len(), channels, "reached={reached:?}");
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        Some(settings_channel(&ctx, "channel-99").id),
    );
    settings_frame(&ctx, &mut app, size, key(egui::Key::Enter));
    assert!(app.selected_channels.contains("channel-99"));
    assert_eq!(app.selected_channels.len(), 51);
}

#[test]
fn settings_channels_keep_identity_across_duplicate_titles_and_column_moves() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 624.0);
    let mut app = settings_app(&ctx, 3);
    for channel in &mut app.subscriptions {
        channel.title = "same title".into();
    }
    settings_frame(&ctx, &mut app, size, vec![]);
    let before: Vec<_> = (0..3)
        .map(|index| settings_channel(&ctx, &format!("channel-{index}")))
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
            settings_channel(&ctx, &format!("channel-{index}")).id,
            previous.id
        );
    }
    let moved = settings_channel(&ctx, "channel-2");
    assert!(before[2].rect.center().x < size.x / 2.0);
    assert!(moved.rect.center().x > size.x / 2.0);
    assert!(fully_visible(&moved));
    assert!(has_text(&output, "renamed channel"));
    settings_click(&ctx, &mut app, moved.rect.center());
    assert_eq!(
        app.selected_channels,
        HashSet::from(["channel-0".into(), "channel-2".into()])
    );
}

#[test]
fn settings_controls_disappear_with_the_closed_popup_and_follow_the_latest_pass() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 624.0);
    let mut app = settings_app(&ctx, 3);
    settings_frame(&ctx, &mut app, size, vec![]);
    assert!(fully_visible(&settings_close(&ctx)));
    for index in 0..3 {
        assert_eq!(
            settings_channel(&ctx, &format!("channel-{index}"))
                .rect
                .height(),
            48.0
        );
    }
    for theme in Theme::ALL {
        assert_eq!(settings_theme(&ctx, theme).rect.size(), Vec2::splat(44.0));
    }
    // the closing frame still paints the fading popup, so its controls exist.
    app.settings_open = false;
    settings_frame(&ctx, &mut app, size, vec![]);
    assert!(ctx.read_response(egui::Id::new("settings_close")).is_some());
    for _ in 0..20 {
        settings_frame(&ctx, &mut app, size, vec![]);
    }
    assert!(!app.settings_visible());
    assert!(ctx.read_response(egui::Id::new("settings_close")).is_none());
    for index in 0..3 {
        assert!(ctx
            .read_response(egui::Id::new((
                "settings_channel",
                format!("channel-{index}")
            )))
            .is_none());
    }
    for theme in Theme::ALL {
        assert!(ctx.read_response(egui::Id::new(("theme", theme))).is_none());
    }
    // a discarded pass must not leave the previous pass's rows behind.
    let mut passes = 0;
    let output = ctx.run(header_input(760.0, vec![]), |ctx| {
        passes += 1;
        app.settings_open = true;
        app.settings_animation(ctx);
        app.header(ctx);
        app.central_panel(ctx);
        app.settings_popup(ctx);
        if passes == 1 {
            assert!(ctx
                .read_response(egui::Id::new(("settings_channel", "channel-1")))
                .is_some());
            app.subscriptions.truncate(1);
            ctx.request_discard("settings controls must come from the latest pass");
        }
    });
    assert_eq!(output.platform_output.num_completed_passes, 2);
    assert!(has_text(&output, "Channel 0"));
    assert!(!has_text(&output, "Channel 1"));
    assert_eq!(settings_channel(&ctx, "channel-0").rect.height(), 48.0);
}

#[test]
fn settings_controls_report_real_clips_for_offscreen_disabled_and_sizing_rows() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = settings_app(&ctx, 100);
    settings_frame(&ctx, &mut app, Vec2::new(760.0, 624.0), vec![]);
    let offscreen = settings_channel(&ctx, "channel-98");
    assert!(!offscreen.interact_rect.is_positive());
    assert!(fully_visible(&settings_channel(&ctx, "channel-0")));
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
                    let clip =
                        egui::Rect::from_min_size(ui.next_widget_position(), Vec2::new(80.0, 20.0));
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
                    for (id, response) in [
                        (egui::Id::new(("settings_channel", "channel-0")), row),
                        (egui::Id::new(("theme", Theme::DarkViolet)), swatch),
                    ] {
                        let read = control(ctx, id);
                        assert_eq!(read.id, response.id);
                        assert_eq!(read.rect, response.rect);
                        // the narrow clip clips interaction, not geometry.
                        assert_eq!(read.interact_rect, ui.clip_rect().intersect(response.rect));
                        assert!(!read.interact_rect.contains_rect(response.rect));
                    }
                });
            });
        });
        // the sizing pass registers the same identities as a rendered one.
        assert!(ctx
            .read_response(egui::Id::new(("settings_channel", "channel-0")))
            .is_some());
        assert!(ctx
            .read_response(egui::Id::new(("theme", Theme::DarkViolet)))
            .is_some());
        assert!(ctx
            .read_response(egui::Id::new(("settings_channel", "channel-1")))
            .is_none());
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
