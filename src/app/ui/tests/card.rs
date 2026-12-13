use super::support::*;

#[test]
fn long_titles_and_channels_are_elided_in_fixed_rows() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        let text = "a very long title or channel ".repeat(30);
        for rows in [1, 2] {
            let galley = ctx.fonts(|fonts| {
                fonts.layout_job(card_text_job(&text, 212.0, rows, 15.0, Color32::WHITE))
            });
            assert_eq!(galley.rows.len(), rows);
            assert!(galley.elided);
            assert!(galley.rect.width() <= 212.01);
        }
    });
}

#[test]
fn video_card_metrics_bound_real_galleys_at_each_zoom() {
    for zoom in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        ctx.set_zoom_factor(zoom);
        let _ = ctx.run(header_input(760.0, vec![]), |_| {});
        let mut app = FeedlessApp::default();
        let mut video = synthetic_video("short");
        for (label, rows) in [("short".to_owned(), 1), ("long title ".repeat(40), 2)] {
            video.title = label;
            let output = ctx.run(header_input(760.0, vec![]), |ctx| {
                app.header(ctx);
                FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
                egui::CentralPanel::default().show(ctx, |ui| {
                    video_card(ui, &video, None, &mut app.images, 260.0, None);
                });
            });
            let card = FEED_FRAME
                .with_borrow_mut(Option::take)
                .unwrap()
                .cards
                .remove(0);
            let metrics = VIDEO_CARD_METRICS;
            assert_eq!(card.rect.height(), 260.0 * 9.0 / 16.0 + 72.0);
            assert_eq!(metrics.body_height(&ctx), 72.0);
            ctx.fonts(|fonts| {
                assert_eq!(
                    fonts
                        .row_height(&egui::FontId::proportional(metrics.title_size))
                        .ceil(),
                    20.0
                );
                assert_eq!(
                    fonts
                        .row_height(&egui::FontId::proportional(metrics.metadata_size))
                        .round(),
                    16.0
                );
            });
            let title = header_text(&output, &video.title);
            assert_eq!(title.galley.rows.len(), rows);
            let metadata = header_text(&output, &video.channel_title);
            assert_near(
                metadata.pos.y,
                title.pos.y + title.galley.size().y + metrics.title_metadata_gap,
            );
            assert!(
                metadata.pos.y + metadata.galley.size().y
                    <= card.rect.bottom() - metrics.bottom_padding
            );
            assert_eq!(
                title.galley.job.sections[0].format.font_id.size,
                metrics.title_size
            );
            assert_eq!(
                metadata.galley.job.sections[0].format.font_id.size,
                metrics.metadata_size
            );
        }
        let _ = ctx.run(header_input(760.0, vec![]), |ctx| {
            for metrics in [
                VIDEO_CARD_METRICS,
                VideoCardMetrics {
                    title_size: 17.0,
                    metadata_size: 13.0,
                    title_rows: 3,
                    metadata_rows: 2,
                    title_metadata_gap: 7.0,
                    top_gap: 11.0,
                    bottom_padding: 9.0,
                    avatar_size: 42.0,
                    avatar_gap: 15.0,
                    thumbnail_aspect: Vec2::new(4.0, 3.0),
                    ..VIDEO_CARD_METRICS
                },
                VideoCardMetrics {
                    avatar_size: 100.0,
                    ..VIDEO_CARD_METRICS
                },
            ] {
                let title_row = ctx.fonts(|fonts| {
                    fonts.row_height(&egui::FontId::proportional(metrics.title_size))
                });
                assert!(
                    metrics.body_height(ctx)
                        >= metrics.top_gap + metrics.avatar_size + metrics.bottom_padding
                );
                assert_eq!(
                    metrics.text_gutter(),
                    metrics.avatar_size + metrics.avatar_gap
                );
                for width in [100.0, 260.0, 700.0] {
                    assert_eq!(
                        metrics.height(ctx, width),
                        metrics.image_height(width) + metrics.body_height(ctx)
                    );
                    for rows in 1..=metrics.title_rows {
                        let title = ctx.fonts(|fonts| {
                            fonts.layout_job(card_text_job(
                                &"title ".repeat(100),
                                (width - metrics.text_gutter()).max(1.0),
                                rows,
                                metrics.title_size,
                                Color32::WHITE,
                            ))
                        });
                        let metadata = ctx.fonts(|fonts| {
                            fonts.layout_job(card_text_job(
                                &"metadata ".repeat(100),
                                (width - metrics.text_gutter()).max(1.0),
                                metrics.metadata_rows,
                                metrics.metadata_size,
                                Color32::WHITE,
                            ))
                        });
                        assert_eq!(title.rows.len(), rows);
                        assert_eq!(metadata.rows.len(), metrics.metadata_rows);
                        assert!(title.size().y <= title_row.ceil() * rows as f32);
                        assert!(
                            metrics.top_gap
                                + title.size().y
                                + metrics.title_metadata_gap
                                + metadata.size().y
                                + metrics.bottom_padding
                                <= metrics.body_height(ctx)
                        );
                    }
                }
            }
        });
    }
}

#[test]
fn card_sizes_do_not_depend_on_title_or_channel_length() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut images = images::ImageCache::default();
    let short = synthetic_video("short");
    let mut long = synthetic_video(&"a long title ".repeat(100));
    long.channel_title = "a long channel ".repeat(100);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let a = ui
                .scope(|ui| video_card(ui, &short, None, &mut images, 260.0, None))
                .response
                .rect;
            let b = ui
                .scope(|ui| video_card(ui, &long, None, &mut images, 260.0, None))
                .response
                .rect;
            assert_eq!(a.size(), b.size());
            assert_eq!(a.width(), 260.0);
            assert_eq!(a.height(), 260.0 * 9.0 / 16.0 + 72.0);
        });
    });
}

#[test]
fn card_hover_feedback_is_thumbnail_only_without_changing_activation() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut images = images::ImageCache::default();
    let video = synthetic_video("example");
    let mut frame = |events, enabled: bool, clipped: bool| {
        let mut activated = false;
        let output = ctx.run(header_input(760.0, events), |ctx| {
            FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
            egui::CentralPanel::default().show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                if clipped {
                    let mut clip = ui.clip_rect();
                    clip.min.x = ui.next_widget_position().x + 130.0;
                    ui.set_clip_rect(clip);
                }
                activated = video_card(ui, &video, None, &mut images, 260.0, None);
            });
        });
        let card = FEED_FRAME
            .with_borrow_mut(Option::take)
            .unwrap()
            .cards
            .remove(0);
        (output, card, activated)
    };
    let (output, card, _) = frame(vec![], true, false);
    let thumbnail = egui::Rect::from_min_size(card.rect.min, Vec2::new(260.0, 260.0 * 9.0 / 16.0));
    let outlined = |output: &egui::FullOutput| {
        output.shapes.iter().any(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Rect(rect) if rect.rect == thumbnail && rect.stroke.width == 2.0
            )
        })
    };
    let text_center = |label| {
        let text = header_text(&output, label);
        text.pos + text.galley.size() / 2.0
    };
    let title = text_center(&video.title);
    for (point, expected) in [
        (thumbnail.center(), true),
        (thumbnail.left_bottom() + Vec2::new(18.0, 26.0), false), // creator avatar
        (title, false),
        (text_center(&video.channel_title), false), // metadata
        (thumbnail.center_bottom() + Vec2::new(0.0, 4.0), false),
        (thumbnail.left_center() - Vec2::new(1.0, 0.0), false),
        (thumbnail.right_center() + Vec2::new(1.0, 0.0), false),
        (thumbnail.center_top() - Vec2::new(0.0, 1.0), false),
        (thumbnail.center_bottom() + Vec2::new(0.0, 1.0), false),
    ] {
        let (output, _, activated) = frame(vec![egui::Event::PointerMoved(point)], true, false);
        assert_eq!(
            output.platform_output.cursor_icon,
            if expected {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Default
            },
            "pointer at {point:?}"
        );
        assert_eq!(outlined(&output), expected, "pointer at {point:?}");
        assert!(!activated);
    }
    for (enabled, clipped) in [(false, false), (true, true)] {
        let point = thumbnail.left_center() + Vec2::new(20.0, 0.0);
        // settle the changed clip/enabled state before testing hover.
        let _ = frame(vec![], enabled, clipped);
        let (output, _, activated) =
            frame(vec![egui::Event::PointerMoved(point)], enabled, clipped);
        assert_eq!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
        assert!(!outlined(&output));
        assert!(!activated);
    }
    let _ = frame(vec![], true, false);
    for pressed in [true, false] {
        let (_, clicked_card, activated) = frame(
            vec![
                egui::Event::PointerMoved(title),
                egui::Event::PointerButton {
                    pos: title,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            true,
            false,
        );
        assert_eq!(clicked_card.id, card.id);
        assert_eq!(clicked_card.rect, card.rect);
        assert_eq!(clicked_card.video_id, video.video_id);
        assert_eq!(activated, !pressed);
    }
    ctx.memory_mut(|memory| memory.request_focus(card.id));
    let (output, _, _) = frame(vec![egui::Event::PointerGone], true, false);
    assert!(outlined(&output));
    assert_eq!(
        output.platform_output.cursor_icon,
        egui::CursorIcon::Default
    );
    let (_, _, activated) = frame(
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        true,
        false,
    );
    assert!(activated);
}

#[test]
fn card_shapes_place_creator_details_below_thumbnail_and_duration_inside_it() {
    for (label, rows) in [("short".to_owned(), 1), ("a long title ".repeat(30), 2)] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut images = images::ImageCache::default();
        let mut video = synthetic_video(&label);
        video.published_at = Utc::now() - chrono::Duration::days(2);
        video.duration = Some(123);
        video.view_count = Some(1_234);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                video_card(ui, &video, None, &mut images, 260.0, None);
            });
        });
        let thumbnail = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("thumbnail");
        assert_eq!(thumbnail.size(), Vec2::new(260.0, 260.0 * 9.0 / 16.0));
        let avatar = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.radius == 18.0 => Some(circle),
                _ => None,
            })
            .expect("creator initials circle");
        assert_eq!(avatar.center.x - avatar.radius, thumbnail.left());
        assert_eq!(avatar.center.y - avatar.radius, thumbnail.bottom() + 8.0);
        let text = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {label}"))
        };
        let title = text(&video.title);
        let creator = text(&video.channel_title);
        let metadata = text(" · 1.2K views · 2 days ago");
        assert_eq!(title.pos.x, thumbnail.left() + 48.0);
        assert_eq!(title.pos.y, thumbnail.bottom() + 8.0);
        assert_eq!(title.galley.rows.len(), rows);
        assert_eq!(title.galley.elided, rows == 2);
        assert_eq!(creator.pos.x, title.pos.x);
        assert_near(metadata.pos.x, creator.pos.x + creator.galley.size().x);
        assert_near(creator.pos.y - title.pos.y - title.galley.size().y, 3.0);
        assert_eq!(creator.pos.y, metadata.pos.y);
        assert_eq!(creator.galley.rows.len(), 1);
        assert_eq!(metadata.galley.rows.len(), 1);
        assert!(creator.galley.elided);
        assert!(!metadata.galley.elided);
        assert!(metadata.pos.x + metadata.galley.size().x <= thumbnail.right() + 0.01);
        assert!(metadata.pos.y + metadata.galley.size().y <= thumbnail.bottom() + 72.0);
        let initials = text("EC");
        assert!(initials.pos.x < title.pos.x);
        let badge = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("duration badge");
        assert!(thumbnail.contains_rect(badge));
        assert_eq!(badge.right(), thumbnail.right() - 6.0);
        assert_eq!(badge.bottom(), thumbnail.bottom() - 6.0);
        let duration = text("2:03");
        assert!(badge.contains_rect(egui::Rect::from_min_size(
            duration.pos,
            duration.galley.size()
        )));
        let duration_labels = output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("2:03")
                )
            })
            .count();
        assert_eq!(duration_labels, 1);

        video.duration = None;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                video_card(ui, &video, None, &mut images, 260.0, None);
            });
        });
        assert!(!output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220)
        )));
    }
}

#[test]
fn card_metadata_stays_bounded_with_long_channels_missing_views_and_narrow_widths() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut images = images::ImageCache::default();
    for width in [60.0, 100.0, 180.0, 260.0, 400.0, 700.0] {
        for channel in [String::new(), "X".into(), "a long channel ".repeat(30)] {
            for views in [None, Some(1_234), Some(u64::MAX)] {
                let mut video = synthetic_video("short");
                video.channel_title = channel.clone();
                video.view_count = views;
                video.published_at = Utc::now() - chrono::Duration::days(2);
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        video_card(ui, &video, None, &mut images, width, None);
                    });
                });
                let title = header_text(&output, &video.title);
                let metadata: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.fallback_color == ctx.style().visuals.weak_text_color() =>
                        {
                            Some((shape.clip_rect, text))
                        }
                        _ => None,
                    })
                    .collect();
                assert!(!metadata.is_empty());
                for (clip, text) in &metadata {
                    assert_eq!(text.galley.rows.len(), 1);
                    assert_near(text.pos.y - title.pos.y - title.galley.size().y, 3.0);
                    assert!(clip.right() <= title.pos.x + width - 48.0 + 0.01);
                    assert!(text.pos.y + text.galley.size().y <= title.pos.y - 8.0 + 72.0);
                    // a glyph can be wider than a tiny card; its paint must still be clipped.
                    let painted =
                        egui::Rect::from_min_size(text.pos, text.galley.size()).intersect(*clip);
                    assert!(painted.right() <= title.pos.x + width - 48.0 + 0.01);
                }
                if metadata.len() == 2 {
                    let channel = metadata[0].1;
                    let suffix = metadata[1].1;
                    assert_eq!(channel.galley.job.text, video.channel_title);
                    assert_eq!(
                        suffix.galley.job.text,
                        format!(" · {}", video_details(&video, Utc::now()))
                    );
                    assert!(!suffix.galley.elided);
                    assert_near(suffix.pos.x, channel.pos.x + channel.galley.size().x);
                    assert!(
                        suffix.pos.x + suffix.galley.size().x <= title.pos.x + width - 48.0 + 0.01
                    );
                    if width == 260.0 && video.channel_title.len() > 100 && views == Some(1_234) {
                        assert!(channel.galley.elided);
                    }
                } else {
                    assert_eq!(metadata.len(), 1);
                    assert_eq!(
                        metadata[0].1.galley.job.text,
                        video_details(&video, Utc::now())
                    );
                    assert!(!metadata[0].1.galley.job.text.starts_with(" · "));
                }
            }
        }
    }
}

#[test]
fn cached_thumbnails_are_retained_and_painted_in_full_without_stretching() {
    for size in [[320, 180], [480, 360], [480, 200], [180, 320]] {
        let ctx = egui::Context::default();
        let source = "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg";
        let resolved = "https://i.ytimg.com/vi/Abc_-012345/mqdefault.jpg";
        let mut video = synthetic_video("cached thumbnail");
        video.thumbnail_url = Some(source.into());
        video.duration = Some(123);
        let mut app = FeedlessApp {
            videos: vec![video.clone()],
            profile: Profile {
                photo_url: Some(source.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut image = egui::ColorImage::new(size, Color32::WHITE);
        for (index, color) in [
            (0, Color32::RED),
            (size[0] - 1, Color32::GREEN),
            (size[0] * (size[1] - 1), Color32::BLUE),
            (size[0] * size[1] - 1, Color32::YELLOW),
        ] {
            image.pixels[index] = color;
        }
        let texture = ctx.load_texture("thumbnail", image, egui::TextureOptions::LINEAR);
        app.images.insert_texture(resolved, texture.clone());
        let avatar = ctx.load_texture(
            "avatar",
            egui::ColorImage::new([42, 42], Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        app.images.insert_texture(source, avatar);
        app.retain_images();
        assert!(app.images.get(&ctx, resolved).is_some());
        assert!(
            app.images.get(&ctx, source).is_some(),
            "avatar URL was changed"
        );
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                video_card(ui, &video, None, &mut app.images, 260.0, None);
            });
        });
        let fitted = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill_texture_id == texture.id() => Some(rect),
                _ => None,
            })
            .expect("resolved thumbnail texture");
        let slot = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == ctx.style().visuals.faint_bg_color => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(
            fitted.uv,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
        );
        assert_eq!(fitted.rect.center(), slot.center());
        assert!(slot.contains_rect(fitted.rect));
        assert_near(fitted.rect.aspect_ratio(), size[0] as f32 / size[1] as f32);
        assert!(
            (fitted.rect.width() - slot.width()).abs() < 0.001
                || (fitted.rect.height() - slot.height()).abs() < 0.001
        );
        if size == [320, 180] {
            assert_eq!(fitted.rect, slot);
        }
        let duration = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(220) => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(
            duration.right_bottom(),
            slot.right_bottom() - Vec2::splat(6.0)
        );
    }
}
