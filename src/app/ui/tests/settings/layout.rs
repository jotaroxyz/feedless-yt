use super::*;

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
    app.work.feed = Some(owner);
    app.work.active = Some(ActiveJob::Feed);
    app.workspace.videos.push(synthetic_video("old feed"));
    let original = app.workspace.selected_channels.clone();
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Apply selection"));
    let row = settings_channel(&ctx, "channel-1").rect;
    let output = settings_click(
        &ctx,
        &mut app,
        egui::pos2(row.right() - 12.0, row.center().y),
    );
    assert_eq!(app.workspace.selected_channels.len(), 2);
    assert!(!has_text(&output, "Apply selection"));
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(!app.busy());
    assert!(app.workspace.videos.is_empty());
    assert_eq!(
        load_state(&Some(path.clone()))
            .unwrap()
            .selected_channels
            .into_iter()
            .collect::<HashSet<_>>(),
        app.workspace.selected_channels
    );
    app.open_settings(&ctx);
    settings_frame(&ctx, &mut app, size, vec![]);
    assert_eq!(app.workspace.selected_channels.len(), 2);
    let row = settings_channel(&ctx, "channel-1").rect;
    assert!(row.center().x < size.x / 2.0);
    settings_click(
        &ctx,
        &mut app,
        egui::pos2(row.left() + 24.0, row.center().y),
    );
    assert_eq!(app.workspace.selected_channels, original);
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
    assert_eq!(app.work.active, Some(ActiveJob::Feed));
    let refresh = app.work.feed.as_ref().unwrap().shared();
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
    assert!(app.workspace.selected_channels.is_empty());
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
    for channel in &mut app.workspace.subscriptions {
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
    assert!(app.workspace.selected_channels.contains("channel-1"));
    assert!(output.platform_output.events.iter().any(|event| matches!(
        event, egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some("Move Channel 1 to selected channels") && info.typ == egui::WidgetType::Button
    )));
    settings_frame(&ctx, &mut app, size, vec![]);
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
    for (channel, texture_id) in app.workspace.subscriptions.iter().zip(ids) {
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
    let channels = app.workspace.subscriptions.len();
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
    assert!(app.workspace.selected_channels.contains("channel-99"));
    assert_eq!(app.workspace.selected_channels.len(), 51);
}

#[test]
fn settings_channels_keep_identity_across_duplicate_titles_and_column_moves() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 624.0);
    let mut app = settings_app(&ctx, 3);
    for channel in &mut app.workspace.subscriptions {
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
    assert_eq!(
        app.workspace.selected_channels,
        HashSet::from(["channel-0".into()])
    );
    app.workspace.subscriptions[2].title = "renamed channel".into();
    app.workspace.subscriptions.swap(0, 2);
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
        app.workspace.selected_channels,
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
            app.workspace.subscriptions.truncate(1);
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

#[test]
fn settings_have_no_manual_refresh_while_busy_or_without_oauth_client() {
    for (busy, client) in [(true, true), (false, false)] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = settings_app(&ctx, 0);
        app.work.active = busy.then_some(ActiveJob::Subscriptions);
        if client {
            app.workspace.client = Some(OAuthClient {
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
        assert!(app.work.events.is_none());
        assert!(app.error.is_none());
    }
}
