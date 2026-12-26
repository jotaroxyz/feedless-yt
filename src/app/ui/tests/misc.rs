use super::support::*;

#[test]
fn login_page_copies_the_pending_google_sign_in_link() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let url = "https://accounts.google.com/o/oauth2/v2/auth?client_id=synthetic&state=synthetic";
    let mut app = FeedlessApp {
        page: Page::Login,
        work: Work {
            active: Some(ActiveJob::Login),
            login_url: Some(url.into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let size = Vec2::new(760.0, 560.0);
    let output = settings_frame_at(&ctx, &mut app, size, 0.0, vec![]);
    assert!(has_text(&output, "Waiting for Google sign-in…"));
    assert!(has_text(&output, "Copy Google sign-in link"));
    let text = header_text(&output, "Copy Google sign-in link");
    let point = text.pos + text.galley.rect.center().to_vec2();
    let mut clicked = None;
    for pressed in [true, false] {
        clicked = Some(settings_frame_at(
            &ctx,
            &mut app,
            size,
            0.1,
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
    assert_eq!(clicked.unwrap().platform_output.copied_text, url);
    app.work.active = None;
    app.work.login_url = None;
    let output = settings_frame_at(&ctx, &mut app, size, 0.2, vec![]);
    assert!(!has_text(&output, "Copy Google sign-in link"));
}

#[test]
fn custom_hover_paints_enter_leave_reversal_and_immediate_focus_without_moving() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.18);
    let frame = |enabled, events| hover_frame(&ctx, enabled, events, super::settings_close_button);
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
                let scroll =
                    super::with_scroll_hover(ui, egui::Id::new("hover_scroll"), |ui, original| {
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
                    });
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
        include_bytes!("../../../../assets/fonts/IBMPlexSans-Regular.ttf")
    );
    assert_eq!(
        definitions.font_data["Signika"].font.as_ref(),
        include_bytes!("../../../../assets/fonts/Signika-Semibold.ttf")
    );
    let brand = header_text(&output, "Feedless");
    assert_eq!(
        brand.galley.job.sections[0].format.font_id,
        egui::FontId::new(24.0, egui::FontFamily::Name("Signika".into()))
    );
}

#[test]
fn preference_errors_survive_successful_feed_events_before_alert_paint() {
    for startup_read in [false, true] {
        let directory = synthetic_path("preference-feed-race").with_extension("");
        let state_path = Some(directory.join("state.json"));
        fs::create_dir_all(preferences_path(&state_path).unwrap()).unwrap();
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let owner = CancelToken::new();
        let cancellation = owner.shared();
        let (tx, rx) = mpsc::channel();
        let mut app = FeedlessApp {
            workspace: Workspace {
                selected_channels: HashSet::from(["channel-a".into()]),
                videos: vec![synthetic_video("previous feed")],
                ..Default::default()
            },
            work: Work {
                feed: Some(owner),
                events: Some(rx),
                sender: Some(tx.clone()),
                active: Some(ActiveJob::Feed),
                ..Default::default()
            },
            page: Page::Feed,
            state_path,
            error: Some("previous feed error".into()),
            ..Default::default()
        };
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
        assert_eq!(app.workspace.videos[0].title, "updated feed");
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
            volume: None,
            discord_presence: false,
            time_limit_minutes: None,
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
fn representative_light_and_dark_ui_render_with_semantic_colors_and_ignore_os_theme() {
    let ctx = egui::Context::default();
    configure_ui(&ctx);
    for theme in [Theme::LightBlue, Theme::DarkViolet] {
        crate::design::theme::apply_theme(&ctx, theme);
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
