use super::*;

#[test]
fn settings_animation_coordinates_opacity_reverses_continuously_and_blocks_closing_input() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let mut app = scrolling_app(100);
    app.workspace.subscriptions = settings_app(&ctx, 100).workspace.subscriptions;
    app.workspace.selected_channels = HashSet::from(["channel-0".into()]);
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
    let refresh = app.work.feed.as_ref().unwrap().shared();
    let selection = app.workspace.selected_channels.clone();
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
            assert_eq!(app.workspace.selected_channels, selection);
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
        assert_eq!(app.workspace.selected_channels, selection);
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
