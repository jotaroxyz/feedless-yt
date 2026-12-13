use super::support::*;

#[test]
fn player_recommendations_take_latest_two_same_channel_and_ten_others() {
    let make = |id: &str, channel: &str, day: u32| {
        let mut video = synthetic_video(id);
        video.video_id = id.to_owned();
        video.channel_id = channel.to_owned();
        video.published_at = DateTime::parse_from_rfc3339(&format!("2024-01-{day:02}T00:00:00Z"))
            .unwrap()
            .with_timezone(&Utc);
        video
    };
    let current = make("current", "channel-a", 28);
    // deliberately shuffled: selection must follow published_at, not order.
    let mut videos = vec![
        make("a-old", "channel-a", 1),
        make("a-new", "channel-a", 27),
        make("a-mid", "channel-a", 15),
        current.clone(),
    ];
    for day in [3, 26, 9, 20, 5, 24, 12, 18, 7, 22, 10, 14] {
        videos.push(make(&format!("b-{day:02}"), "channel-b", day));
    }
    let (same, others) = super::player_recommendations(&videos, &current);
    fn ids<'a>(list: &[&'a Video]) -> Vec<&'a str> {
        list.iter().map(|video| video.video_id.as_str()).collect()
    }
    assert_eq!(ids(&same), ["a-new", "a-mid"]);
    assert_eq!(others.len(), 10);
    assert_eq!(ids(&others)[0], "b-26");
    assert!(others.iter().all(|video| video.channel_id == "channel-b"));
    assert!(others
        .windows(2)
        .all(|pair| pair[0].published_at > pair[1].published_at));
    // no channel on the playing video: nothing is same-channel.
    let mut orphan = current.clone();
    orphan.channel_id.clear();
    let (same, others) = super::player_recommendations(&videos, &orphan);
    assert!(same.is_empty());
    assert_eq!(others.len(), 10);
    assert_eq!(others[0].video_id, "a-new");
}

#[test]
fn player_layout_shares_the_feed_cap_and_keeps_both_recommendation_sections_on_the_right() {
    for (size, monitor, zoom) in [
        (Vec2::new(760.0, 624.0), 1920.0, 1.0),
        (Vec2::new(1920.0, 1080.0), 1920.0, 1.0),
        (Vec2::new(1200.0, 2000.0), 1920.0, 1.25),
        (Vec2::new(760.0, 624.0), 1920.0, 1.5),
    ] {
        let ctx = egui::Context::default();
        configure_ui(&ctx);
        ctx.set_zoom_factor(zoom);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let mut videos: Vec<_> = (0..40)
            .map(|index| {
                let mut video = synthetic_video(&format!("video {index}"));
                video.video_id = format!("{index:011}");
                video.channel_id = if index < 20 { "channel-a" } else { "channel-b" }.into();
                video
            })
            .collect();
        videos[0].title = "Playing title".into();
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(videos[0].clone()),
            videos,
            ..Default::default()
        };
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size / zoom)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .monitor_size = Some(Vec2::new(monitor / zoom, 2160.0 / zoom));
        let output = ctx.run(input, |ctx| {
            FEED_FRAME.with_borrow_mut(|frame| *frame = Some(FeedFrame::default()));
            app.header(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                let available = ui.available_rect_before_wrap();
                let content = super::content_rect(available, ctx);
                app.feed_view(ui, ctx);
                let bounds = app.player_bounds.unwrap();
                assert_near(
                    content.width(),
                    (size.x / zoom - 16.0).min(monitor / zoom * 0.8),
                );
                assert_near(content.center().x, size.x / zoom / 2.0);
                let scroll_width = egui::style::ScrollStyle::solid().allocated_width();
                assert_near(
                    bounds.width(),
                    (content.width() - scroll_width - CARD_GAP) * 0.7,
                );
                assert_near(bounds.top(), content.top());
                assert_near(bounds.left(), content.left());
                // like the feed, the scrollbar hugs the window's right
                // edge even when the centered content cap binds.
                let scrollbar = FEED_FRAME
                    .with_borrow(|frame| frame.as_ref().and_then(|frame| frame.scrollbar))
                    .expect("reserved scrollbar");
                assert_near(scrollbar.right(), available.right());
                assert_near(
                    scrollbar.width(),
                    egui::style::ScrollStyle::solid().bar_width,
                );
            });
        });
        assert!(!has_text(&output, "← Back to feed"));
        let bounds = app.player_bounds.unwrap();
        assert!(header_text(&output, "Playing title").pos.y > bounds.bottom());
        assert!(header_text(&output, "Want more?").pos.x > bounds.right());
        if has_text(&output, "For you") {
            assert!(header_text(&output, "For you").pos.x > bounds.right());
        }
        let frame = FEED_FRAME.with_borrow_mut(Option::take).unwrap();
        for (heading, same_channel) in [("Want more?", true), ("For you", false)] {
            if !has_text(&output, heading) {
                continue;
            }
            let text = header_text(&output, heading);
            assert_eq!(
                text.galley.job.sections[0].format.font_id,
                egui::FontId::new(22.0, egui::FontFamily::Name("Signika".into()))
            );
            if let Some(first) = frame
                .cards
                .iter()
                .find(|card| (card.video_id.parse::<usize>().unwrap() < 20) == same_channel)
            {
                assert_near(
                    first.rect.top() - text.pos.y - text.galley.size().y,
                    TITLE_CARD_GAP,
                );
            }
        }
        let same: Vec<_> = frame
            .cards
            .iter()
            .filter(|card| card.video_id.parse::<usize>().unwrap() < 20)
            .collect();
        let other: Vec<_> = frame
            .cards
            .iter()
            .filter(|card| card.video_id.parse::<usize>().unwrap() >= 20)
            .collect();
        // sections cap at 2 same-channel and 10 other-channel videos.
        assert_eq!(same.len(), 2);
        assert_eq!(other.len(), 10);
        assert!(frame
            .cards
            .iter()
            .all(|card| card.video_id != "00000000000" && card.rect.left() > bounds.right()));
    }
}

#[test]
fn player_is_sixteen_by_nine_and_stays_below_the_header() {
    for size in [
        Vec2::new(760.0, 560.0 + HEADER_HEIGHT),
        Vec2::new(1100.0, 760.0),
        Vec2::new(1600.0, 600.0),
    ] {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let mut app = FeedlessApp {
            screen: Screen::Feed,
            playing: Some(synthetic_video("example")),
            ..Default::default()
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.header(ctx);
            let content = ctx.available_rect();
            assert_near(content.top(), HEADER_HEIGHT);
            assert_near(content.bottom(), size.y);
            egui::CentralPanel::default().show(ctx, |ui| {
                app.feed_view(ui, ctx);
            });
            let bounds = app.player_bounds.unwrap();
            assert!(bounds.top() >= content.top());
            assert!(bounds.bottom() <= content.bottom());
            assert!((bounds.width() / bounds.height() - 16.0 / 9.0).abs() < 0.001);
            assert!(bounds.left() >= 0.0 && bounds.right() <= size.x);
        });
    }
}

#[test]
fn player_detail_gaps_are_tight_and_channel_text_fits_the_avatar() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = FeedlessApp {
        screen: Screen::Feed,
        playing: Some(synthetic_video("example")),
        ..Default::default()
    };
    let size = Vec2::new(1100.0, 760.0);
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| {
            app.header(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                app.feed_view(ui, ctx);
            });
        },
    );
    let bounds = app.player_bounds.unwrap();
    let title = header_text(&output, "example");
    assert_near(title.pos.y - bounds.bottom(), 7.0);
    let avatar = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Circle(circle)
                if circle.radius == 21.0
                    && circle.center.x < bounds.center().x
                    && circle.center.y > bounds.bottom() =>
            {
                Some(circle.center)
            }
            _ => None,
        })
        .unwrap();
    let title_bottom = title.pos.y + title.galley.size().y;
    assert_near(avatar.y - 21.0 - title_bottom, 9.0);
    let name = header_text(&output, "Example channel");
    let subscribers = header_text(&output, "Subscribers unavailable");
    assert_near(subscribers.pos.y - (name.pos.y + name.galley.size().y), 5.0);
    let text_bottom = subscribers.pos.y + subscribers.galley.size().y;
    assert!(
        text_bottom <= avatar.y + 21.0 + 0.1,
        "channel text bottom {text_bottom} below avatar bottom {} (name {}+{}, subscribers {}+{})",
        avatar.y + 21.0,
        name.pos.y,
        name.galley.size().y,
        subscribers.pos.y,
        subscribers.galley.size().y
    );
}

#[test]
fn player_page_scrolls_as_one_area_over_the_recommendations() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let videos: Vec<_> = (0..40)
        .map(|index| {
            let mut video = synthetic_video(&format!("video {index}"));
            video.video_id = format!("{index:011}");
            video.channel_id = if index < 20 { "channel-a" } else { "channel-b" }.into();
            video
        })
        .collect();
    let mut app = FeedlessApp {
        screen: Screen::Feed,
        playing: Some(videos[0].clone()),
        videos,
        ..Default::default()
    };
    let size = Vec2::new(1100.0, 760.0);
    let mut run = |events: Vec<egui::Event>| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                app.header(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.feed_view(ui, ctx);
                });
            },
        );
        app.player_bounds.unwrap()
    };
    let first = run(vec![]);
    let pointer = egui::pos2(first.right() + 80.0, first.center().y);
    let _ = run(vec![
        egui::Event::PointerMoved(pointer),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -300.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let scrolled = run(vec![]);
    assert!(
        scrolled.top() < first.top() - 50.0,
        "player bounds did not scroll with the page: {} -> {}",
        first.top(),
        scrolled.top()
    );
}
