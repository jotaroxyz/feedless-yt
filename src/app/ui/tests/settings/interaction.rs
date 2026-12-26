use super::*;
#[cfg(windows)]
use crate::app::SessionKind;
use std::time::{Duration, Instant};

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
    assert_eq!(toggle.rect.size(), Vec2::new(44.0, 24.0));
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
    settings_frame(&ctx, &mut app, size, vec![]);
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
fn settings_time_limit_toggle_defaults_to_30_edits_minutes_and_persists() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let directory = synthetic_path("time-limit-settings").with_extension("");
    let mut app = settings_app(&ctx, 2);
    app.state_path = Some(directory.join("state.json"));
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Time limit"));
    assert!(!has_text(&output, "Remind after"));
    let toggle = control(&ctx, egui::Id::new("time_limit_switch"));
    assert_eq!(toggle.rect.size(), Vec2::new(44.0, 24.0));
    assert_eq!(app.preferences.time_limit_minutes, None);
    settings_click(&ctx, &mut app, toggle.rect.center());
    assert_eq!(app.preferences.time_limit_minutes, Some(30));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(30)
    );
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Remind after"));
    assert!(has_text(&output, "min"));
    let value = header_text(&output, "30");
    let center = value.pos + value.galley.rect.center().to_vec2();
    let moved = center + Vec2::new(15.0, 0.0);
    for events in [
        vec![egui::Event::PointerMoved(center)],
        vec![
            egui::Event::PointerMoved(center),
            egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        vec![egui::Event::PointerMoved(moved)],
        vec![
            egui::Event::PointerMoved(moved),
            egui::Event::PointerButton {
                pos: moved,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    ] {
        settings_frame(&ctx, &mut app, size, events);
    }
    let minutes = app.preferences.time_limit_minutes.unwrap();
    assert_ne!(minutes, 30);
    assert!((1..=1440).contains(&minutes));
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        Some(minutes)
    );
    let toggle = control(&ctx, egui::Id::new("time_limit_switch"));
    settings_click(&ctx, &mut app, toggle.rect.center());
    assert_eq!(app.preferences.time_limit_minutes, None);
    assert_eq!(
        load_preferences(&app.state_path)
            .unwrap()
            .time_limit_minutes,
        None
    );
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Remind after"));
    fs::remove_dir_all(directory).unwrap();
}

fn reminder_frame(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
            events,
            ..Default::default()
        },
        |ctx| {
            app.poll_time_limit(ctx);
            app.header(ctx);
            app.central_panel(ctx);
            app.settings_popup(ctx);
            #[cfg(windows)]
            app.session_popup(ctx);
            app.time_limit_popup(ctx);
        },
    )
}

fn reminder_click(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    output: &egui::FullOutput,
    label: &str,
) -> egui::FullOutput {
    let text = header_text(output, label);
    let point = text.pos + text.galley.rect.center().to_vec2();
    for _ in 0..4 {
        reminder_frame(ctx, app, size, vec![egui::Event::PointerMoved(point)]);
    }
    let mut clicked = None;
    for pressed in [true, false] {
        clicked = Some(reminder_frame(
            ctx,
            app,
            size,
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
    clicked.unwrap()
}

#[test]
fn time_limit_reminder_renders_and_buttons_respond() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let mut app = FeedlessApp {
        page: Page::Feed,
        ..Default::default()
    };
    let directory = synthetic_path("time-limit-reminder").with_extension("");
    app.state_path = Some(directory.join("state.json"));
    app.set_time_limit(Some(30));
    app.time_limit.started_at = Some(Instant::now() - Duration::from_secs(31 * 60));
    let mut output = None;
    for _ in 0..25 {
        output = Some(reminder_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(app.time_limit.reminder_open);
    assert!(has_text(&output, "Time's up"));
    assert!(has_text(
        &output,
        "You've reached your time limit. Turn off the app."
    ));
    assert!(has_text(&output, "Close app"));
    assert!(has_text(&output, "Dismiss"));
    assert!(app.modal_visible() && app.popup_visible());
    let popup = egui::containers::AreaState::load(&ctx, egui::Id::new("time_limit_popup"))
        .unwrap()
        .rect();
    assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(popup));
    let closed = reminder_click(&ctx, &mut app, size, &output, "Close app");
    assert!(app.time_limit.reminder_open);
    assert!(closed.viewport_output.values().any(|viewport| viewport
        .commands
        .iter()
        .any(|command| matches!(command, egui::ViewportCommand::Close))));
    let output = reminder_frame(&ctx, &mut app, size, vec![]);
    let _ = reminder_click(&ctx, &mut app, size, &output, "Dismiss");
    assert!(!app.time_limit.reminder_open);
    assert!(app.time_limit.reminded);
    assert!(!app.modal_visible());
    let after = reminder_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&after, "Time's up"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn time_limit_reminder_opens_over_settings_and_disables_it() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let mut app = settings_app(&ctx, 2);
    app.time_limit.reminder_open = true;
    let mut output = None;
    for _ in 0..25 {
        output = Some(reminder_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(app.settings_open && app.settings_visible());
    assert!(app.time_limit.reminder_open);
    assert!(has_text(&output, "Settings"));
    assert!(has_text(&output, "Time's up"));
    assert!(
        !control(&ctx, egui::Id::new("time_limit_switch")).enabled(),
        "settings controls are inert while the reminder is open"
    );
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let backdrops: Vec<_> = output
        .shapes
        .iter()
        .enumerate()
        .filter_map(|(index, shape)| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill == Color32::from_black_alpha(184) && rect.rect == screen =>
            {
                Some(index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(backdrops.len(), 2);
    let settings_title = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Settings")
        })
        .unwrap();
    let reminder_title = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Time's up")
        })
        .unwrap();
    assert!(settings_title < backdrops[1]);
    assert!(backdrops[1] < reminder_title);
    let _ = reminder_click(&ctx, &mut app, size, &output, "Dismiss");
    assert!(!app.time_limit.reminder_open);
    assert!(app.settings_open && app.modal_visible());
    for _ in 0..2 {
        reminder_frame(&ctx, &mut app, size, vec![]);
    }
    assert!(control(&ctx, egui::Id::new("time_limit_switch")).enabled());
}

#[cfg(windows)]
#[test]
fn time_limit_reminder_waits_for_visible_sign_in_session() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp {
        page: Page::Feed,
        ..Default::default()
    };
    app.time_limit.reminder_open = true;
    app.begin_session(SessionKind::Connect, crate::cookies::session::HOME, None);
    let mut output = None;
    for _ in 0..25 {
        output = Some(reminder_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(app.session_visible());
    assert!(app.time_limit.reminder_open);
    assert!(app.modal_visible());
    assert!(has_text(&output, "Sign in to YouTube"));
    assert!(!has_text(&output, "Time's up"));
    app.cookies.session = None;
    let mut output = None;
    for _ in 0..3 {
        output = Some(reminder_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(has_text(&output, "Time's up"));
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
    assert!(app.notice.is_none());
    app.open_settings(&ctx);
    for _ in 0..20 {
        settings_frame(&ctx, &mut app, size, vec![]);
    }
    settings_click(&ctx, &mut app, settings_close(&ctx).rect.center());
    assert!(!app.settings_open);
    assert!(app.notice.is_none());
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
