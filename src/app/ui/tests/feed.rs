use super::support::*;

#[test]
fn empty_watch_history_hides_section_and_progress_bars_use_saved_fraction() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(3);
    let size = Vec2::new(760.0, 624.0);
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Watch history"));
    let feed = header_text(&output, "For you");
    assert_near(feed.pos.y, HEADER_HEIGHT + FEED_PADDING);
    let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
    assert!(frame.progress_bars.is_empty());
    // seed progress for the first card and a history entry.
    let mut video = app.videos[0].clone();
    video.video_id = "Abc_-012345".into();
    video.duration = Some(100);
    app.videos[0] = video.clone();
    app.watch_history = vec![video.clone()];
    app.watch_progress.insert(
        video.video_id.clone(),
        WatchProgress {
            video_id: video.video_id.clone(),
            position_seconds: 25,
            duration_seconds: Some(100),
        },
    );
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Watch history"));
    assert!(!has_text(&output, "Show all"));
    let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
    let bar = frame
        .progress_bars
        .iter()
        .find(|(id, _, _, _)| id == &video.video_id)
        .expect("progress bar");
    assert_near(bar.2, 0.25);
    // partial bar: soft bottom-left only (interior right end stays square).
    assert_eq!(
        bar.3,
        egui::Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 8.0,
            se: 0.0,
        }
    );
    // moved, not duplicated: exactly one card, in the shelf row.
    assert_eq!(
        frame
            .cards
            .iter()
            .filter(|c| c.video_id == video.video_id)
            .count(),
        1
    );
    let card = frame
        .cards
        .iter()
        .find(|c| c.video_id == video.video_id)
        .unwrap();
    let history = header_text(&output, "Watch history");
    let feed = header_text(&output, "For you");
    assert!(card.rect.top() > history.pos.y + history.galley.size().y);
    assert!(card.rect.bottom() <= feed.pos.y + 0.1);
    assert_near(bar.1.left(), card.rect.left());
    assert_near(bar.1.width(), card.rect.width() * 0.25);
    // full bar reaches the right edge: both bottom corners are soft.
    app.watch_progress
        .get_mut(&video.video_id)
        .unwrap()
        .position_seconds = 100;
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
    let _ = settings_frame(&ctx, &mut app, size, vec![]);
    let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
    let full = frame
        .progress_bars
        .iter()
        .find(|(id, _, _, _)| id == &video.video_id)
        .expect("full progress bar");
    assert_near(full.2, 1.0);
    assert_eq!((full.3.sw, full.3.se), (8.0, 8.0));
}

#[test]
fn watch_history_overflow_button_opens_full_page_and_brand_returns() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(3);
    let size = Vec2::new(760.0, 624.0);
    app.watch_history = (0..5)
        .map(|index| {
            let mut video = synthetic_video(&format!("watched {index}"));
            video.video_id = format!("hist{index:07}");
            video
        })
        .collect();
    feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Show all"));
    let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
    let button = frame.show_all_button.expect("show-all button");
    let shelf_history = frame
        .cards
        .iter()
        .filter(|card| card.video_id.starts_with("hist"))
        .count();
    assert_eq!(shelf_history, frame.columns.saturating_sub(1));
    // thumbnail-height, level with the shelf thumbnails.
    assert_near(
        button.height(),
        VIDEO_CARD_METRICS.image_height(frame.width),
    );
    if let Some(card) = frame
        .cards
        .iter()
        .find(|card| card.video_id.starts_with("hist"))
    {
        assert_near(button.top(), card.rect.top());
    }
    // click the button: the full-page history replaces the feed.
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
    assert!(app.watch_history_open);
    FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Watch history"));
    assert!(!has_text(&output, "For you"));
    assert!(!has_text(&output, "Show all"));
    let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
    assert!(frame.show_all_button.is_none());
    for index in 0..5 {
        assert!(
            frame
                .cards
                .iter()
                .any(|card| card.video_id == format!("hist{index:07}")),
            "history page missing card {index}"
        );
    }
    // the header brand returns from the history page to the feed.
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
    assert!(!app.watch_history_open);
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
            app.watch_history = vec![synthetic_video("history")];
            if !selected {
                app.selected_channels.clear();
            }
            if loading {
                app.active_job = Some(ActiveJob::Feed);
            }
            feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
            FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
            let output = settings_frame(&ctx, &mut app, size, vec![]);
            let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
            let (_, _, _, viewport) = frame.scroll.unwrap();
            let history = header_text(&output, "Watch history");
            let feed = header_text(&output, "For you");
            let (_, width) = grid_layout(viewport.width() - FEED_PADDING * 2.0);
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
                VIDEO_CARD_METRICS.height(&ctx, width) + CARD_GAP * 2.0,
            );
            if let Some(first) = frame
                .cards
                .iter()
                .find(|card| card.video_id.starts_with("test-"))
            {
                assert_near(
                    first.rect.top() - feed.pos.y - feed.galley.size().y,
                    FEED_HEADING_GAP,
                );
            }
            if count > 0 {
                let short = Vec2::new(380.0, 312.0);
                let bottom = feed_frame(&ctx, &mut app, short, Some(f32::MAX), vec![]);
                assert!(bottom.cards.iter().any(|card| card.visible));
            } else if selected && !loading {
                // the history shelf itself is the content; no empty-feed message.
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
        let mut identity = None;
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
            let _ = ctx.run(input, |ctx| {
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                app.header(ctx);
                let frame =
                    egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::ZERO);
                egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                    FEED_FRAME.with_borrow_mut(|frame| {
                        frame.as_mut().unwrap().available = Some(ui.available_rect_before_wrap());
                    });
                    app.feed_view(ui, ctx);
                });
            });
            let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
            let available = frame.available.unwrap();
            let (scroll_id, offset, _, inner) = frame.scroll.unwrap();
            let scrollbar = frame.scrollbar.unwrap();
            let scroll_style = egui::style::ScrollStyle::solid();
            assert_near(ctx.pixels_per_point(), zoom * native_scale);
            assert_near(
                inner.width() + scroll_style.allocated_width(),
                available.width(),
            );
            assert_near(scrollbar.right(), window_width);
            assert_near(
                frame.inner_width + 2.0 * FEED_PADDING + scroll_style.allocated_width(),
                expected_width,
            );
            assert_near(inner.top(), available.top());
            assert_near(inner.bottom(), available.bottom());
            assert_near(offset, 0.0);
            assert_near(scrollbar.width(), scroll_style.bar_width);
            let first = &frame.cards[0];
            assert_near(
                first.rect.left(),
                (window_width - expected_width) / 2.0 + FEED_PADDING,
            );
            let last_column_right = first.rect.left() + frame.inner_width;
            assert_near(
                window_width - last_column_right,
                (window_width - expected_width) / 2.0
                    + FEED_PADDING
                    + scroll_style.allocated_width(),
            );
            let ids = (scroll_id, frame.grid_id, first.id);
            assert_eq!(*identity.get_or_insert(ids), ids);
            assert_eq!(first.video_id, "test-0");
            assert!(frame.cards.iter().any(|card| card.visible));
            for card in &frame.cards {
                assert_near(card.rect.width(), frame.width);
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
    for count in [1, 2, 3, 100, 1000, 101] {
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
            let ctx = egui::Context::default();
            apply_theme(&ctx);
            let mut app = scrolling_app(count);
            let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
            let (_, _, extent, viewport) = top.scroll.unwrap();
            assert_eq!(top.columns, columns);
            let pitch = VIDEO_CARD_METRICS.height(&ctx, top.width) + CARD_GAP;
            let max_offset = (extent.y - viewport.height()).max(0.0);
            // include row transitions and the scroll area's clipping margin.
            for offset in [
                0.0,
                top.prefix - 0.5,
                top.prefix,
                top.prefix + pitch - 0.5,
                top.prefix + pitch,
                top.prefix + pitch + 0.5,
                max_offset / 2.0,
                max_offset,
            ] {
                let offset = offset.min(max_offset);
                let frame = feed_frame(&ctx, &mut app, size, Some(offset), vec![]);
                let (scroll_id, actual_offset, extent, viewport) = frame.scroll.unwrap();
                assert_eq!(scroll_id, top.scroll.unwrap().0);
                assert_eq!(frame.grid_id, top.grid_id);
                assert_near(actual_offset, offset);
                let scroll_style = egui::style::ScrollStyle::solid();
                let available = frame.available.unwrap();
                assert_near(
                    frame.inner_width,
                    (available.width() - scroll_style.allocated_width() - 2.0 * FEED_PADDING)
                        .max(0.0),
                );
                let (actual_columns, actual_width) = grid_layout(frame.inner_width);
                assert_eq!(columns, actual_columns);
                assert_near(frame.width, actual_width);
                let scrollbar = frame.scrollbar.expect("reserved scrollbar");
                assert_near(scrollbar.width(), scroll_style.bar_width);
                assert_near(scrollbar.right(), available.right());
                for card in &frame.cards {
                    assert!(
                        card.rect.right() <= scrollbar.left() - scroll_style.bar_inner_margin + 0.1
                    );
                    assert!(!card.rect.intersects(scrollbar));
                }
                let used_columns = columns.min(count);
                let used_width =
                    used_columns as f32 * frame.width + CARD_GAP * (used_columns - 1) as f32;
                assert!(extent.x >= FEED_PADDING + used_width - 0.1);
                assert!(extent.x <= viewport.width() + 0.1);
                assert_near(
                    viewport.width() - 2.0 * FEED_PADDING,
                    columns as f32 * frame.width + CARD_GAP * (columns - 1) as f32,
                );
                assert_near(
                    extent.y,
                    frame.prefix + count.div_ceil(columns) as f32 * pitch - CARD_GAP + FEED_PADDING,
                );
                let clip_margin = ctx.style().visuals.clip_rect_margin;
                let first =
                    ((offset - clip_margin - frame.prefix).max(0.0) / pitch).floor() as usize;
                let last = ((offset + viewport.height() + clip_margin - frame.prefix).max(0.0)
                    / pitch)
                    .ceil() as usize
                    + 1;
                let rows = count.div_ceil(columns);
                let first = if last > rows {
                    rows.saturating_sub(last - first)
                } else {
                    first
                };
                let last = last.min(rows);
                assert_eq!(frame.rows, first..last);
                assert_eq!(
                    frame.cards.len(),
                    (last * columns).min(count) - first * columns
                );
                assert!(
                    frame.cards.len() < 24,
                    "constructed {} of {count}",
                    frame.cards.len()
                );
                let clip = viewport.expand(ctx.style().visuals.clip_rect_margin);
                for index in 0..count {
                    let rect = egui::Rect::from_min_size(
                        viewport.min
                            + Vec2::new(
                                FEED_PADDING + (index % columns) as f32 * (frame.width + CARD_GAP),
                                frame.prefix + (index / columns) as f32 * pitch - offset,
                            ),
                        Vec2::new(frame.width, VIDEO_CARD_METRICS.height(&ctx, frame.width)),
                    );
                    let constructed = (first * columns..last * columns).contains(&index);
                    assert!(
                        !clip.intersects(rect) || constructed,
                        "visible card {index} skipped"
                    );
                    if constructed {
                        let card = &frame.cards[index - first * columns];
                        assert_eq!(card.video_id, format!("test-{index}"));
                        assert_near(card.rect.min.distance(rect.min), 0.0);
                        assert_near(card.rect.max.distance(rect.max), 0.0);
                    }
                }
                if offset == max_offset {
                    if max_offset > 0.0 {
                        assert_near(
                            viewport.bottom() - frame.cards.last().unwrap().rect.bottom(),
                            FEED_PADDING,
                        );
                    }
                    assert_eq!(
                        frame.cards.last().unwrap().video_id,
                        format!("test-{}", count - 1)
                    );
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
    let scrollbar = top.scrollbar.unwrap();
    let pos = scrollbar.center();
    feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerMoved(pos)],
    );
    let pressed = feed_frame(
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
    assert!(pressed.scroll.unwrap().1 > top.scroll.unwrap().1);
    let after_click = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert_near(after_click.scroll.unwrap().1, pressed.scroll.unwrap().1);
    assert!(after_click.rows.start > top.rows.start);
    assert_ne!(after_click.cards[0].video_id, top.cards[0].video_id);
    assert!(after_click.cards.iter().any(|card| card.visible));

    let pos = egui::pos2(
        scrollbar.center().x,
        scrollbar.bottom() - scrollbar.height() / 4.0,
    );
    let dragged = feed_frame(
        &ctx,
        &mut app,
        size,
        None,
        vec![egui::Event::PointerMoved(pos)],
    );
    assert!(dragged.scroll.unwrap().1 > after_click.scroll.unwrap().1);
    let after_drag = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert_near(after_drag.scroll.unwrap().1, dragged.scroll.unwrap().1);
    assert!(after_drag.rows.start > after_click.rows.start);
    assert_ne!(after_drag.cards[0].video_id, after_click.cards[0].video_id);
    assert!(after_drag.cards.iter().any(|card| card.visible));
    let released = feed_frame(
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
    for frame in [&pressed, &after_click, &dragged, &after_drag, &released] {
        assert!(frame.cards.iter().all(|card| !card.clicked));
    }
    assert!(app.playing.is_none());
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
    let (_, _, extent, viewport) = top.scroll.unwrap();
    let bottom = extent.y - viewport.height();
    feed_frame(&ctx, &mut app, narrow, Some(bottom), vec![]);
    for (size, count) in [
        (Vec2::new(1200.0, 760.0), 1000),
        (Vec2::new(1200.0, 760.0), 7),
        (narrow, 1),
    ] {
        app.videos.truncate(count);
        let frame = feed_frame(&ctx, &mut app, size, None, vec![]);
        let (_, offset, extent, viewport) = frame.scroll.unwrap();
        assert_near(offset, (extent.y - viewport.height()).max(0.0));
        assert!(frame.cards.iter().any(|card| card.visible));
        let pitch = VIDEO_CARD_METRICS.height(&ctx, frame.width) + CARD_GAP;
        for (index, card) in frame.cards.iter().enumerate() {
            assert_near(
                card.rect.top(),
                viewport.top()
                    + frame.prefix
                    + (frame.rows.start + index / frame.columns) as f32 * pitch
                    - offset,
            );
        }
        assert_eq!(
            frame.cards.last().unwrap().video_id,
            format!("test-{}", count - 1)
        );
        let next = feed_frame(&ctx, &mut app, size, None, vec![]);
        assert_near(next.scroll.unwrap().1, offset);
    }
}

#[test]
fn clearing_a_scrolled_feed_reveals_the_empty_state_and_keeps_it_scrollable() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let size = Vec2::new(760.0, 624.0);
    feed_frame(&ctx, &mut app, size, Some(f32::MAX), vec![]);
    app.videos.clear();
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Watch history"));
    assert!(has_text(&output, "No videos found yet."));

    let short = Vec2::new(380.0, 312.0);
    let frame = feed_frame(&ctx, &mut app, short, Some(0.0), vec![]);
    let (_, _, extent, viewport) = frame.scroll.unwrap();
    let offset = (extent.y - viewport.height()).max(0.0);
    assert!(offset > 0.0);
    feed_frame(&ctx, &mut app, short, Some(offset), vec![]);
    let output = settings_frame(&ctx, &mut app, short, vec![]);
    assert!(has_text(&output, "No videos found yet."));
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
    let target = middle
        .cards
        .iter()
        .find(|card| {
            card.visible
                && moved.cards.iter().any(|current| {
                    current.video_id == card.video_id
                        && moved.scroll.unwrap().3.contains(current.rect.center())
                })
        })
        .unwrap();
    assert_near(moved.scroll.unwrap().1, 3270.0);
    assert_ne!(middle.rows.start, moved.rows.start);
    let same = moved
        .cards
        .iter()
        .find(|card| card.video_id == target.video_id)
        .unwrap();
    assert_eq!(same.id, target.id);
    assert_eq!(middle.grid_id, moved.grid_id);
    let pos = same.rect.center();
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
            clicked = frame.cards.into_iter().find(|card| card.clicked);
        }
    }
    let clicked = clicked.expect("scrolled card received the click");
    assert_eq!(clicked.video_id, target.video_id);
    assert_eq!(clicked.id, target.id);
    assert!(app
        .error
        .as_deref()
        .unwrap()
        .contains("Invalid YouTube video ID"));
    assert!(app.playing.is_none());
    assert_eq!(app.videos.len(), 1000);

    app.videos.rotate_left(3);
    let reordered = feed_frame(&ctx, &mut app, size, Some(3000.0), vec![]);
    let resized = feed_frame(
        &ctx,
        &mut app,
        Vec2::new(1200.0, 760.0),
        Some(2300.0),
        vec![],
    );
    for frame in [&reordered, &resized] {
        let same = frame
            .cards
            .iter()
            .find(|card| card.video_id == target.video_id)
            .unwrap();
        assert_eq!(same.id, target.id);
        assert_eq!(frame.grid_id, middle.grid_id);
    }
}

#[test]
fn virtual_feed_responds_to_wheel_input_over_the_cards() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = scrolling_app(1000);
    let size = Vec2::new(900.0, 760.0);
    let top = feed_frame(&ctx, &mut app, size, Some(0.0), vec![]);
    let pos = top.scroll.unwrap().3.center();
    let scrolled = feed_frame(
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
    assert!(scrolled.scroll.unwrap().1 > 0.0);
    let next = feed_frame(&ctx, &mut app, size, None, vec![]);
    assert!(next.cards.iter().any(|card| card.visible));
    assert!(next.cards[0].rect.top() < top.cards[0].rect.top());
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
