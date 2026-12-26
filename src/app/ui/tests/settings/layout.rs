use super::*;
use crate::design::tokens::SPACE_SM;

#[test]
fn settings_switch_rows_anchor_controls_after_titles_and_center_vertically() {
    for (discord, time_limit) in [(false, false), (true, true)] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = settings_app(&ctx, 2);
        app.preferences.discord_presence = discord;
        app.preferences.time_limit_minutes = time_limit.then_some(30);
        let output = settings_frame(&ctx, &mut app, Vec2::new(1100.0, 760.0), vec![]);
        for (label, id) in [
            (
                "Discord Rich Presence",
                egui::Id::new("discord_presence_switch"),
            ),
            ("Time limit", egui::Id::new("time_limit_switch")),
        ] {
            let title = header_text(&output, label);
            let toggle = control(&ctx, id);
            assert!(fully_visible(&toggle));
            assert_eq!(toggle.rect.size(), Vec2::new(44.0, 24.0));
            assert_near(
                toggle.rect.left(),
                title.pos.x + title.galley.size().x + SPACE_SM,
            );
            assert_near(
                toggle.rect.center().y,
                title.pos.y + title.galley.rect.center().y,
            );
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
fn settings_popup_fits_content_and_recenters_after_resize_and_cookie_status_changes() {
    for count in [0, 2, 100] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = settings_app(&ctx, count);
        #[cfg(not(windows))]
        {
            app.preferences.cookies =
                crate::data::preferences::CookieSource::File(synthetic_path("cookies"));
        }
        let frame = super::super::settings_window_frame(&ctx.style());
        assert_eq!(frame.inner_margin, ctx.style().spacing.window_margin * 3.0);
        let tall = Vec2::new(1100.0, 1000.0);
        let mut normal_height = None;
        for mode in 0..3 {
            #[cfg(windows)]
            {
                app.cookies.status = [
                    super::super::CookieStatus::Connected,
                    super::super::CookieStatus::NotConnected,
                    super::super::CookieStatus::Checking,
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
                        assert!(has_text(&output, "Sign in to YouTube"));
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
            let bar = scroll_bar(&output, &ctx, |bar| {
                (bar.center().x < bounds.center().x) == selected
            });
            assert_near(bar.width(), solid.bar_width);
            assert_near(bar.height(), 240.0);
            for index in (usize::from(!selected)..count).step_by(2) {
                let row = settings_channel(&ctx, &format!("channel-{index}"));
                assert_near(row.rect.right(), bar.left() - solid.bar_inner_margin);
            }
            if count == 100 {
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
                    let row = super::super::settings_channel_row(
                        ui,
                        &app.workspace.subscriptions[0],
                        &mut app.images,
                        true,
                    );
                    let swatch = super::super::theme_swatch(ui, Theme::DarkViolet, true);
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
                        assert_eq!(read.interact_rect, ui.clip_rect().intersect(response.rect));
                        assert!(!read.interact_rect.contains_rect(response.rect));
                    }
                });
            });
        });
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
