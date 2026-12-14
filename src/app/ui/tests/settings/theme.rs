use super::*;

#[test]
fn swatches_switch_by_mouse_and_keyboard_without_applying_channels_or_cancelling_work() {
    for count in [0, 3] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let directory = synthetic_path("theme-input").with_extension("");
        let mut app = settings_app(&ctx, count);
        app.state_path = Some(directory.join("state.json"));
        app.work.active = Some(ActiveJob::Feed);
        let selection = app.workspace.selected_channels.clone();
        let owner = CancelToken::new();
        let cancellation = owner.shared();
        app.work.feed = Some(owner);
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
        assert_eq!(app.workspace.selected_channels, selection);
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
            app.work.active = Some(ActiveJob::Subscriptions);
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
            app.work.active = Some(ActiveJob::Subscriptions);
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
            assert!(app.work.feed_refresh);
            fs::remove_dir_all(directory).unwrap();
        }
    }
}
