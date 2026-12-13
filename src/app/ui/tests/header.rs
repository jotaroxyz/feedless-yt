use super::support::*;

#[test]
fn bundled_logos_keep_transparency_aspect_and_icon_sizes() {
    let header = image::load_from_memory(include_bytes!("../../../../assets/header-logo.png"))
        .unwrap()
        .into_rgba8();
    let header_dark =
        image::load_from_memory(include_bytes!("../../../../assets/header-logo-dark.png"))
            .unwrap()
            .into_rgba8();
    let icon_bytes = include_bytes!("../../../../assets/icon.png");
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

    let ico = include_bytes!("../../../../assets/icon.ico");
    let u16_at = |offset| u16::from_le_bytes(ico[offset..offset + 2].try_into().unwrap());
    let u32_at = |offset| u32::from_le_bytes(ico[offset..offset + 4].try_into().unwrap()) as usize;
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
        include_bytes!("../../../../assets/header-logo.png").as_slice(),
        include_bytes!("../../../../assets/header-logo-dark.png").as_slice(),
    ]
    .map(|bytes| {
        let image = image::load_from_memory(bytes).unwrap().into_rgba8();
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        )
    });
    assert_ne!(logos[0], logos[1]);
    // one context per test: a fresh one rebuilds the font atlas, which dwarfs the frames.
    let ctx = egui::Context::default();
    configure_ui(&ctx);
    for (screen, scale) in [1.0, 1.25, 1.5, 1.75, 2.0]
        .into_iter()
        .flat_map(|scale| [Screen::Login, Screen::Feed].map(|screen| (screen, scale)))
    {
        ctx.set_zoom_factor(scale);
        let _ = ctx.run(header_input(760.0, vec![]), |_| {});
        assert_near(ctx.pixels_per_point(), scale);
        let mut app = FeedlessApp {
            screen,
            ..Default::default()
        };
        let mut previous = None;
        for theme in Theme::ALL.into_iter().chain([Theme::LightViolet]) {
            crate::design::theme::apply_theme(&ctx, theme);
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
        crate::design::theme::apply_theme(&ctx, theme);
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
        playback: Some(playing_state(synthetic_video("playing"))),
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
    assert!(app.playing().is_none());
    assert!(app.playback.is_none());
}

#[test]
fn shared_header_has_only_brand_version_and_avatar_with_equal_side_insets() {
    // one context per test: a fresh one rebuilds the font atlas, which dwarfs the frames.
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    // one app per test too: a fresh one decodes the bundled logo again on every combo.
    let mut app = FeedlessApp {
        profile: Profile {
            name: "a very long username ".repeat(30),
            photo_url: None,
        },
        ..Default::default()
    };
    for scale in [1.0, 1.5, 2.0] {
        ctx.set_zoom_factor(scale);
        for screen in [Screen::Login, Screen::Feed] {
            for (settings_open, with_photo) in [false, true]
                .into_iter()
                .flat_map(|settings| [false, true].map(|photo| (settings, photo)))
            {
                for viewport_width in [300.0, 760.0, 1100.0] {
                    let _ = ctx.run(header_input(viewport_width, vec![]), |_| {});
                    let width = viewport_width / scale;
                    app.screen = screen;
                    app.settings_open = settings_open;
                    app.profile.photo_url = if with_photo {
                        let url = "https://example.com/avatar.png";
                        app.images.insert_texture(
                            url,
                            ctx.load_texture(
                                "profile",
                                egui::ColorImage::new([42, 42], Color32::WHITE),
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                        Some(url.into())
                    } else {
                        None
                    };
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
                playback: Some(playing_state(synthetic_video("example"))),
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
            assert!(app.playing().is_some());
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
            assert!(app.playing().is_some());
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
        playback: Some(playing_state(synthetic_video("example"))),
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
    assert!(app.playing().is_some(), "settings overlays the player");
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
