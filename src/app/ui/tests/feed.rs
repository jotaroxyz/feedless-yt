use super::support::*;
use std::fs;

fn clear_history_button(ctx: &egui::Context) -> egui::Response {
    control(ctx, egui::Id::new("clear_watch_history"))
}

#[test]
fn empty_watch_history_hides_section_and_progress_bars_use_saved_fraction() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(3);
    let size = Vec2::new(760.0, 624.0);
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Watch history"));
    let feed = header_text(&output, "For you");
    assert_near(feed.pos.y, HEADER_HEIGHT + FEED_PADDING);
    assert!(watched_bars(&output).is_empty());
    let mut video = app.workspace.videos[0].clone();
    video.video_id = "Abc_-012345".into();
    video.duration = Some(100);
    app.workspace.videos[0] = video.clone();
    app.workspace.watch_history = vec![video.clone()];
    app.workspace.watch_progress.insert(
        video.video_id.clone(),
        WatchProgress {
            video_id: video.video_id.clone(),
            position_seconds: 25,
            duration_seconds: Some(100),
        },
    );
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Watch history"));
    assert!(!has_text(&output, "Show all"));
    let thumbnails = |ctx: &egui::Context, app: &FeedlessApp| -> (egui::Rect, egui::Rect) {
        let card = feed_cards(ctx, app)
            .into_iter()
            .find(|(video_id, _)| video_id == &video.video_id)
            .expect("history card")
            .1;
        (
            card.rect,
            egui::Rect::from_min_size(
                card.rect.min,
                Vec2::new(
                    card.rect.width(),
                    VIDEO_CARD_METRICS.image_height(card.rect.width()),
                ),
            ),
        )
    };
    let (card, image) = thumbnails(&ctx, &app);
    let (bar, rounding) = watched_bar(image, Some(0.25)).expect("partial watched bar");
    assert_eq!(
        rounding,
        egui::Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 8.0,
            se: 0.0,
        }
    );
    assert_eq!(watched_bars(&output), vec![bar]);
    assert_near(bar.left(), card.left());
    assert_near(bar.width(), card.width() * 0.25);
    assert_eq!(count_text(&output, &video.title), 1);
    let history = header_text(&output, "Watch history");
    let feed = header_text(&output, "For you");
    assert!(card.top() > history.pos.y + history.galley.size().y);
    assert!(card.bottom() <= feed.pos.y + 0.1);
    app.workspace
        .watch_progress
        .get_mut(&video.video_id)
        .unwrap()
        .position_seconds = 100;
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    let (card, image) = thumbnails(&ctx, &app);
    let (full, rounding) = watched_bar(image, Some(1.0)).expect("full watched bar");
    assert_near(full.width(), card.width());
    assert_eq!((rounding.sw, rounding.se), (8.0, 8.0));
    assert_eq!(watched_bars(&output), vec![full]);
}

#[test]
fn watch_history_overflow_button_opens_full_page_and_brand_returns() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(3);
    let size = Vec2::new(760.0, 624.0);
    app.workspace.watch_history = (0..5)
        .map(|index| {
            let mut video = synthetic_video(&format!("watched {index}"));
            video.video_id = format!("hist{index:07}");
            video
        })
        .collect();
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Show all"));
    let layout = feed_layout(&ctx, &app);
    let button = control(&ctx, egui::Id::new("show_all_history")).rect;
    let shelf_history = feed_cards(&ctx, &app)
        .iter()
        .filter(|(video_id, _)| video_id.starts_with("hist"))
        .count();
    assert_eq!(shelf_history, layout.columns.saturating_sub(1));
    assert_near(
        button.height(),
        VIDEO_CARD_METRICS.image_height(layout.width),
    );
    if let Some(card) = feed_cards(&ctx, &app)
        .iter()
        .find(|(video_id, _)| video_id.starts_with("hist"))
    {
        assert_near(button.top(), card.1.rect.top());
    }
    let point = button.center();
    for pressed in [true, false] {
        let _ = feed_frame(
            &ctx,
            &mut app,
            size,
            Some(0.0),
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
    }
    assert_eq!(app.page, Page::History);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Watch history"));
    assert!(!has_text(&output, "For you"));
    assert!(!has_text(&output, "Show all"));
    let cards = feed_cards(&ctx, &app);
    for index in 0..5 {
        assert!(
            cards
                .iter()
                .any(|(video_id, _)| video_id == &format!("hist{index:07}")),
            "history page missing card {index}"
        );
    }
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
    assert_eq!(app.page, Page::Feed);
}

#[test]
fn watch_history_headings_place_a_compact_right_aligned_clear_button() {
    for page in [Page::Feed, Page::History] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = scrolling_app(3);
        let mut video = synthetic_video("watched");
        video.video_id = "watched-001".into();
        app.workspace.watch_history = vec![video];
        app.page = page;
        let size = Vec2::new(760.0, 624.0);
        let frame = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let output = &frame.output;
        let heading = header_text(output, "Watch history");
        let button = clear_history_button(&ctx);
        let layout = &frame.layout;
        assert!(has_text(output, "Clear history"));
        assert_near(
            button.rect.right(),
            layout.content.left() + FEED_PADDING + layout.inner_width,
        );
        assert!(button.rect.top() >= heading.pos.y - 0.1);
        assert!(button.rect.bottom() <= heading.pos.y + heading.galley.size().y + 0.1);
        assert!(button.rect.height() <= heading.galley.size().y + 0.1);
        assert_near(
            button.rect.center().y,
            heading.pos.y + heading.galley.size().y / 2.0,
        );
        if page == Page::Feed {
            assert!(has_text(output, "For you"));
        } else {
            assert!(!has_text(output, "For you"));
        }
    }
}

#[test]
fn clear_history_buttons_clear_and_persist_watch_history_for_shelf_and_page() {
    for page in [Page::Feed, Page::History] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let path = synthetic_path("ui-clear-history");
        let mut app = scrolling_app(3);
        let mut video = synthetic_video("watched");
        video.video_id = "watched-001".into();
        app.workspace.watch_history = vec![video.clone()];
        app.workspace.watch_progress.insert(
            video.video_id.clone(),
            WatchProgress {
                video_id: video.video_id.clone(),
                position_seconds: 25,
                duration_seconds: Some(100),
            },
        );
        app.state_path = Some(path.clone());
        app.page = page;
        let size = Vec2::new(760.0, 624.0);
        let _ = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        let point = clear_history_button(&ctx).rect.center();
        let mut clicked_output = None;
        for pressed in [true, false] {
            let frame = feed_frame(
                &ctx,
                &mut app,
                size,
                Some(0.0),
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
            if !pressed {
                clicked_output = Some(frame.output);
            }
        }
        let output = clicked_output.unwrap();
        assert!(output.platform_output.events.iter().any(|event| matches!(
            event,
            egui::output::OutputEvent::Clicked(info)
                if info.typ == egui::WidgetType::Button
                    && info.label.as_deref() == Some("Clear watch history")
        )));
        assert!(app.workspace.watch_history.is_empty());
        assert!(app.workspace.watch_progress.is_empty());
        let saved = load_state(&Some(path.clone())).unwrap();
        assert!(saved.watch_history.is_empty());
        assert!(saved.watch_progress.is_empty());
        assert_eq!(app.page, page);
        let after = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
        if page == Page::History {
            assert!(has_text(&after.output, "No videos watched yet."));
        } else {
            assert!(!has_text(&after.output, "Watch history"));
        }
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn feed_sections_reserve_an_empty_card_row_above_for_you() {
    for size in [Vec2::new(760.0, 624.0), Vec2::new(300.0, 760.0)] {
        for (count, selected, loading) in [
            (3, true, false),
            (0, true, false),
            (0, true, true),
            (0, false, false),
        ] {
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = scrolling_app(count);
            app.workspace.watch_history = vec![synthetic_video("history")];
            if !selected {
                app.workspace.selected_channels.clear();
            }
            if loading {
                app.work.active = Some(ActiveJob::Feed);
            }
            feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            let layout = feed_layout(&ctx, &app);
            let viewport = layout.viewport();
            let history = header_text(&output, "Watch history");
            let feed = header_text(&output, "For you");
            assert_near(history.pos.x, viewport.left() + FEED_PADDING);
            assert_near(history.pos.y, viewport.top() + FEED_PADDING);
            assert_near(feed.pos.x, history.pos.x);
            for heading in [history, feed] {
                assert_eq!(
                    heading.galley.job.sections[0].format.font_id,
                    egui::FontId::new(22.0, egui::FontFamily::Name("Signika".into()))
                );
            }
            assert_near(
                feed.pos.y - history.pos.y - history.galley.size().y,
                VIDEO_CARD_METRICS.height(&ctx, layout.width) + CARD_GAP * 2.0,
            );
            if let Some(first) = feed_cards(&ctx, &app)
                .iter()
                .find(|(video_id, _)| video_id.starts_with("test-"))
            {
                assert_near(
                    first.1.rect.top() - feed.pos.y - feed.galley.size().y,
                    FEED_HEADING_GAP,
                );
            }
            if count > 0 {
                let short = Vec2::new(380.0, 312.0);
                let bottom = feed_frame(&ctx, &mut app, short, Some(f32::MAX), vec![]);
                assert!(bottom.cards.iter().any(|(_, card)| card.visible()));
            } else if selected && !loading {
                assert!(!has_text(&output, "No videos found yet."));
            } else {
                let message = if !selected {
                    "Choose channels to shape your feed."
                } else {
                    "Loading your selected channels…"
                };
                assert!(has_text(&output, message));
            }
        }
    }
}

#[test]
fn feed_width_tracks_the_monitor_without_changing_height_or_identity() {
    for (zoom, native_scale) in [(1.0, 1.0), (1.25, 2.0)] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.set_zoom_factor(zoom);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let mut app = scrolling_app(1000);
        for (window_width, monitor_width, expected_width) in [
            (760.0, Some(1600.0), 760.0),
            (1400.0, Some(1600.0), 1280.0),
            (1400.0, Some(1200.0), 960.0),
            (1400.0, None, 1400.0),
            (1400.0, Some(1600.0), 1280.0),
        ] {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(window_width, 1000.0),
                )),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.monitor_size = monitor_width.map(|width| Vec2::new(width, 1200.0));
            viewport.native_pixels_per_point = Some(native_scale);
            let render = |ctx: &egui::Context, app: &mut FeedlessApp| {
                app.header(ctx);
                let frame =
                    egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
                egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                    app.feed_view(ui, ctx);
                });
            };
            let output = ctx.run(input.clone(), |ctx| render(ctx, &mut app));
            let mut replay = input.clone();
            replay.events.clear();
            let _ = ctx.run(replay, |ctx| render(ctx, &mut app));
            let layout = feed_layout(&ctx, &app);
            let available = layout.available;
            let viewport = layout.viewport();
            let scroll_style = egui::style::ScrollStyle::solid();
            let scrollbar = scroll_bar(&output, &ctx, |bar| {
                (bar.right() - available.right()).abs() < 0.1
            });
            assert_near(ctx.pixels_per_point(), zoom * native_scale);
            assert_near(
                viewport.width() + scroll_style.allocated_width(),
                available.width(),
            );
            assert_near(scrollbar.right(), window_width);
            assert_near(
                scrollbar.left(),
                viewport.right() + scroll_style.bar_inner_margin,
            );
            assert_near(
                layout.inner_width + 2.0 * FEED_PADDING + scroll_style.allocated_width(),
                expected_width,
            );
            assert_near(viewport.top(), available.top());
            assert_near(viewport.bottom(), available.bottom());
            assert_near(scrollbar.width(), scroll_style.bar_width);
            let card = feed_cards(&ctx, &app)
                .into_iter()
                .find(|(video_id, _)| video_id == "test-0")
                .expect("first card")
                .1;
            assert_near(
                card.rect.left(),
                (window_width - expected_width) / 2.0 + FEED_PADDING,
            );
            let last_column_right = card.rect.left() + layout.inner_width;
            assert_near(
                window_width - last_column_right,
                (window_width - expected_width) / 2.0
                    + FEED_PADDING
                    + scroll_style.allocated_width(),
            );
            assert_near(card.rect.top(), available.top() + layout.prefix);
            assert!(feed_cards(&ctx, &app)
                .iter()
                .any(|(_, card)| card.visible()));
            for (_, card) in feed_cards(&ctx, &app) {
                assert_near(card.rect.width(), layout.width);
                assert_near(
                    card.rect.height() - VIDEO_CARD_METRICS.body_height(&ctx),
                    card.rect.width() * 9.0 / 16.0,
                );
                assert!(
                    card.rect.right() <= scrollbar.left() - scroll_style.bar_inner_margin + 0.1
                );
            }
        }
    }
}

#[test]
fn virtual_feed_geometry_and_actual_card_constructions() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    for count in [1, 2, 3, 100, 1000, 101] {
        let mut app = scrolling_app(count);
        for (columns, screen_width) in [
            (1, 300.0),
            (1, 595.0),
            (2, 596.0),
            (2, 597.0),
            (2, 600.0),
            (3, 900.0),
            (4, 1200.0),
        ] {
            let size = Vec2::new(screen_width, 760.0);
            let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
            assert_eq!(top.layout.columns, columns);
            let layout = top.layout;
            let pitch = layout.pitch;
            let viewport = layout.viewport();
            let rows = count.div_ceil(columns);
            let extent = layout.prefix + rows as f32 * pitch - CARD_GAP + FEED_PADDING;
            let max_offset = (extent - viewport.height()).max(0.0);
            for offset in [
                0.0,
                layout.prefix - 0.5,
                layout.prefix,
                layout.prefix + pitch - 0.5,
                layout.prefix + pitch,
                layout.prefix + pitch + 0.5,
                max_offset / 2.0,
                max_offset,
            ] {
                let offset = offset.min(max_offset);
                let frame = feed_frame(&ctx, &mut app, size, Some(offset), vec![]);
                assert_eq!(frame.layout.columns, columns);
                assert_near(frame.layout.width, layout.width);
                assert_near(
                    frame.layout.inner_width,
                    (layout.content.width()
                        - egui::style::ScrollStyle::solid().allocated_width()
                        - 2.0 * FEED_PADDING)
                        .max(0.0),
                );
                let (actual_columns, actual_width) = grid_layout(frame.layout.inner_width);
                assert_eq!(columns, actual_columns);
                assert_near(frame.layout.width, actual_width);
                let scroll_style = egui::style::ScrollStyle::solid();
                let scrollbar = scroll_bar(&frame.output, &ctx, |bar| {
                    (bar.right() - layout.available.right()).abs() < 0.1
                });
                assert_near(scrollbar.width(), scroll_style.bar_width);
                for (_, card) in &frame.cards {
                    assert!(
                        card.rect.right() <= scrollbar.left() - scroll_style.bar_inner_margin + 0.1
                    );
                    assert!(!card.rect.intersects(scrollbar));
                }
                assert_near(
                    viewport.width() - 2.0 * FEED_PADDING,
                    columns as f32 * layout.width + CARD_GAP * (columns - 1) as f32,
                );
                let clip_margin = ctx.style().visuals.clip_rect_margin;
                let first =
                    ((offset - clip_margin - layout.prefix).max(0.0) / pitch).floor() as usize;
                let last = ((offset + viewport.height() + clip_margin - layout.prefix).max(0.0)
                    / pitch)
                    .ceil() as usize
                    + 1;
                let first = if last > rows {
                    rows.saturating_sub(last - first)
                } else {
                    first
                };
                let last = last.min(rows);
                let expected: Vec<String> = (first * columns..(last * columns).min(count))
                    .map(|index| format!("test-{index}"))
                    .collect();
                assert_eq!(frame.video_ids(), expected);
                let clip = viewport.expand(clip_margin);
                for index in 0..count {
                    let rect = egui::Rect::from_min_size(
                        viewport.min
                            + Vec2::new(
                                FEED_PADDING + (index % columns) as f32 * (layout.width + CARD_GAP),
                                layout.prefix + (index / columns) as f32 * pitch - offset,
                            ),
                        Vec2::new(layout.width, VIDEO_CARD_METRICS.height(&ctx, layout.width)),
                    );
                    let constructed = (first * columns..last * columns).contains(&index);
                    assert!(
                        !clip.intersects(rect) || constructed,
                        "visible card {index} skipped"
                    );
                    if constructed {
                        let card = frame
                            .card(&format!("test-{index}"))
                            .expect("constructed card");
                        assert_near(card.rect.min.distance(rect.min), 0.0);
                        assert_near(card.rect.max.distance(rect.max), 0.0);
                    }
                }
                if offset == max_offset {
                    if max_offset > 0.0 {
                        assert_near(
                            viewport.bottom() - frame.cards.last().unwrap().1.rect.bottom(),
                            FEED_PADDING,
                        );
                    }
                    assert_eq!(frame.cards.last().unwrap().0, format!("test-{}", count - 1));
                }
            }
        }
    }
}

#[test]
fn virtual_feed_scrollbar_click_and_drag_update_cards_without_activation() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    ctx.style_mut(|style| style.spacing.scroll = egui::style::ScrollStyle::thin());
    let original_scroll_style = ctx.style().spacing.scroll;
    let mut app = scrolling_app(100);
    let size = Vec2::new(564.0, 760.0);
    let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let scrollbar = scroll_bar(&top.output, &ctx, |_| true);
    let pos = scrollbar.center();
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerMoved(pos)],
    );
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let after_click = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert!(after_click.offset > top.offset);
    assert!(after_click.cards[0].1.rect.top() < top.cards[0].1.rect.top());
    assert_ne!(after_click.cards[0].0, top.cards[0].0);
    assert!(after_click.cards.iter().any(|(_, card)| card.visible()));
    let steady = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert_eq!(steady.cards, after_click.cards);

    let pos = egui::pos2(
        scrollbar.center().x,
        scrollbar.bottom() - scrollbar.height() / 4.0,
    );
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerMoved(pos)],
    );
    let after_drag = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert!(after_drag.offset > after_click.offset);
    assert_ne!(after_drag.cards[0].0, after_click.cards[0].0);
    assert!(after_drag.cards.iter().any(|(_, card)| card.visible()));
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let released = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert_eq!(released.cards, after_drag.cards);
    assert!(app.playing().is_none());
    assert!(app.error.is_none());
    assert_eq!(ctx.style().spacing.scroll, original_scroll_style);
}

#[test]
fn virtual_feed_clamps_after_resize_and_shrink_without_a_blank_frame() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let narrow = Vec2::new(300.0, 760.0);
    let top = feed_frame(&ctx, &mut app, narrow, Some(0.0), vec![]);
    let rows = 1000usize.div_ceil(top.layout.columns);
    let extent = top.layout.prefix + rows as f32 * top.layout.pitch - CARD_GAP + FEED_PADDING;
    let bottom = extent - top.layout.viewport().height();
    feed_frame(&ctx, &mut app, narrow, Some(bottom), vec![]);
    for (size, count) in [
        (Vec2::new(1200.0, 760.0), 1000),
        (Vec2::new(1200.0, 760.0), 7),
        (narrow, 1),
    ] {
        app.workspace.videos.truncate(count);
        feed_frame(&ctx, &mut app, size, None, vec![]);
        let frame = feed_frame(&ctx, &mut app, size, None, vec![]);
        let layout = frame.layout;
        let viewport = layout.viewport();
        let rows = count.div_ceil(layout.columns);
        let extent = layout.prefix + rows as f32 * layout.pitch - CARD_GAP + FEED_PADDING;
        assert!(frame.cards.iter().any(|(_, card)| card.visible()));
        if extent > viewport.height() {
            assert_near(
                viewport.bottom() - frame.cards.last().unwrap().1.rect.bottom(),
                FEED_PADDING,
            );
        } else {
            assert_near(frame.offset, 0.0);
            assert_near(
                frame.cards.last().unwrap().1.rect.bottom(),
                viewport.top() + extent - FEED_PADDING,
            );
        }
        let first = frame.cards[0].1;
        for (_, card) in &frame.cards {
            let column = ((card.rect.left() - layout.content.left() - FEED_PADDING)
                / (layout.width + CARD_GAP))
                .round();
            assert_near(
                card.rect.left(),
                layout.content.left() + FEED_PADDING + column * (layout.width + CARD_GAP),
            );
            let row = ((card.rect.top() - first.rect.top()) / layout.pitch).round();
            assert_near(card.rect.top(), first.rect.top() + row * layout.pitch);
        }
        assert_eq!(frame.cards.last().unwrap().0, format!("test-{}", count - 1));
        let next = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert_eq!(next.cards, frame.cards);
    }
}

#[test]
fn clearing_a_scrolled_feed_reveals_the_empty_state_and_keeps_it_scrollable() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let size = Vec2::new(760.0, 624.0);
    feed_frame(&ctx, &mut app, size, Some(f32::MAX), vec![]);
    app.workspace.videos.clear();
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Watch history"));
    assert!(has_text(&output, "No videos found yet."));

    let short = Vec2::new(380.0, 312.0);
    let frame = feed_frame(&ctx, &mut app, short, Some(0.0), vec![]);
    assert!(frame.cards.is_empty());
    let output = settings_frame(&ctx, &mut app, short, vec![]);
    let message = header_text(&output, "No videos found yet.");
    let viewport = feed_layout(&ctx, &app).viewport();
    assert!(message.pos.y >= viewport.top());
    assert!(message.pos.y + message.galley.size().y <= viewport.bottom());
}

#[test]
fn virtual_feed_preserves_video_ids_and_scrolled_click_target() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let size = Vec2::new(900.0, 760.0);
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let middle = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
    let moved = feed_frame(&ctx, &mut app, size, Some(3270.0), vec![]);
    let viewport = moved.layout.viewport();
    let target = middle
        .cards
        .iter()
        .find(|(video_id, card)| {
            card.visible()
                && moved
                    .card(video_id)
                    .is_some_and(|current| viewport.contains(current.rect.center()))
        })
        .map(|(video_id, _)| video_id.clone())
        .unwrap();
    assert_ne!(
        middle.layout.row(&middle.cards[0].1, 3000.0),
        moved.layout.row(&moved.cards[0].1, 3270.0)
    );
    let same = moved.card(&target).expect("scrolled target card");
    let middle_target = middle.card(&target).expect("middle target card");
    assert_near(same.rect.left(), middle_target.rect.left());
    let pos = same.rect.center();
    let hits: Vec<&str> = moved
        .cards
        .iter()
        .filter(|(_, card)| card.rect.contains(pos))
        .map(|(video_id, _)| video_id.as_str())
        .collect();
    assert_eq!(hits, [target.as_str()]);
    let title = app
        .workspace
        .videos
        .iter()
        .find(|video| video.video_id == target)
        .unwrap()
        .title
        .clone();
    let mut clicked = None;
    for pressed in [true, false] {
        let frame = feed_frame(
            &ctx,
            &mut app,
            size,
            None,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        if !pressed {
            clicked = Some(frame);
        }
    }
    let clicked = clicked.unwrap();
    assert!(
        clicked
            .output
            .platform_output
            .events
            .iter()
            .any(|event| matches!(
                event, egui::output::OutputEvent::Clicked(info)
                    if info.label.as_deref() == Some(title.as_str())
            )),
        "the scrolled card under the pointer received the click"
    );
    assert!(app
        .error
        .as_deref()
        .unwrap()
        .contains("Invalid YouTube video ID"));
    assert!(app.playing().is_none());
    assert_eq!(app.workspace.videos.len(), 1000);

    app.workspace.videos.rotate_left(3);
    let reordered = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
    let resized = feed_frame(
        &ctx,
        &mut app,
        Vec2::new(1200.0, 760.0),
        Some(2300.0),
        vec![],
    );
    let reordered_card = reordered
        .card(&target)
        .expect("target card survives reorder");
    assert_near(reordered_card.rect.width(), same.rect.width());
    assert_near(reordered_card.rect.height(), same.rect.height());
    assert!(resized.card(&target).is_some());
}

#[test]
fn virtual_feed_responds_to_wheel_input_over_the_cards() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let size = Vec2::new(900.0, 760.0);
    let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let pos = top.layout.viewport().center();
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -300.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let scrolled = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert!(scrolled.offset > 0.0);
    assert!(scrolled.cards[0].1.rect.top() < top.cards[0].1.rect.top());
    let next = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert!(next.cards.iter().any(|(_, card)| card.visible()));
    assert!(next.cards[0].1.rect.top() < top.cards[0].1.rect.top());
}

#[test]
fn grid_columns_fill_available_width_with_equal_cards() {
    for available in [240.0, 760.0, 1100.0, 1600.0] {
        let (columns, width) = grid_layout(available);
        assert!((1..=4).contains(&columns));
        assert!(
            (columns as f32 * width + CARD_GAP * (columns - 1) as f32 - available).abs() < 0.001
        );
    }
}
