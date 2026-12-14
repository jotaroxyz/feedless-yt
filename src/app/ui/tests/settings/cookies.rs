use super::*;

#[cfg(windows)]
#[test]
fn first_run_cookie_popup_blocks_until_the_browser_is_connected() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let directory = synthetic_path("cookie-popup").with_extension("");
    let state = directory.join("state.json");
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp {
        page: Page::Feed,
        state_path: Some(state.clone()),
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    signed_in(&mut app);
    assert!(app.cookie_popup_open());
    let mut output = popup_frame(&ctx, &mut app, size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut app, size, vec![]);
        app.cookies.status == super::super::CookieStatus::NotConnected
    });
    assert!(has_text(&output, "Connect your browser"));
    assert!(output_contains(&output, "Load unpacked"));
    assert!(
        has_text(&output, "Not connected"),
        "probe should have failed"
    );
    let output = popup_click_label(&ctx, &mut app, size, &output, "Continue");
    assert!(!app.preferences.cookie_setup_completed);
    assert!(has_text(&output, "Connect your browser"));
    app.services.cookie_checker = Some(Arc::new(cookie_check_ok));
    let _checked = popup_click_label(&ctx, &mut app, size, &output, "Check connection");
    settle(|| {
        let _ = popup_frame(&ctx, &mut app, size, vec![]);
        app.cookies.status == super::super::CookieStatus::Connected
    });
    assert_eq!(app.cookies.status, super::super::CookieStatus::Connected);
    let output = popup_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Connected"));
    let _ = popup_click_label(&ctx, &mut app, size, &output, "Continue");
    assert!(app.preferences.cookie_setup_completed);
    assert!(!app.cookie_popup_open());
    let saved = load_preferences(&Some(state)).unwrap();
    assert!(saved.cookie_setup_completed);
    assert_eq!(
        saved.cookies,
        crate::data::preferences::CookieSource::ConnectedBrowser
    );
    let output = popup_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Connect your browser"));
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn startup_cookie_refresh_replaces_the_cache_only_when_the_browser_is_running() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let directory = synthetic_path("session-refresh").with_extension("");
    let session = directory.join("youtube-cookies.dpapi");
    let mut app = FeedlessApp {
        page: Page::Feed,
        session_path: Some(session.clone()),
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            cookie_refresher: Some(Arc::new(cookie_refresh_none)),
            ..Default::default()
        },
        ..Default::default()
    };
    app.preferences.cookie_setup_completed = true;
    app.start_cookie_refresh(&ctx);
    settle(|| {
        app.poll_cookie_refresh();
        app.cookies.refresh.is_none()
    });
    assert!(app.cookies.refresh.is_none());
    assert_eq!(app.cookies.status, super::super::CookieStatus::Unknown);
    assert!(crate::cookies::cache::load(&session, None).is_none());
    app.services.cookie_refresher = Some(Arc::new(cookie_refresh_snapshot));
    app.start_cookie_refresh(&ctx);
    settle(|| {
        app.poll_cookie_refresh();
        app.cookies.refresh.is_none()
    });
    assert!(app.cookies.refresh.is_none());
    assert_eq!(app.cookies.status, super::super::CookieStatus::Unknown);
    let cached = crate::cookies::cache::load(&session, None).unwrap();
    assert!(String::from_utf8_lossy(&cached).contains("SAPISID"));
    assert!(crate::cookies::cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn saved_session_counts_as_connected_when_the_live_probe_fails() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let directory = synthetic_path("session-saved").with_extension("");
    let session = directory.join("youtube-cookies.dpapi");
    assert!(crate::cookies::cache::store(&session, SYNTHETIC_COOKIES, None).is_ok());
    assert!(crate::cookies::cache::has_valid(&session, None));
    let size = Vec2::new(1100.0, 1000.0);
    let mut app = settings_app(&ctx, 2);
    app.session_path = Some(session.clone());
    app.services.cookie_checker = Some(Arc::new(cookie_check_failed));
    let _ = settings_frame(&ctx, &mut app, size, vec![]);
    settle(|| {
        app.poll_cookie_check();
        app.cookies.status != super::super::CookieStatus::Checking
    });
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Connection via saved session"));
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.fill == Color32::from_rgb(46, 158, 98)
    )));
    assert!(!has_text(&output, "Not connected"));
    app.cookies.status = super::super::CookieStatus::Unknown;
    app.reload_cookie_status(&ctx);
    assert_eq!(app.cookies.status, super::super::CookieStatus::Checking);
    settle(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, super::super::CookieStatus::SavedSession);
    assert!(app.cookies.check_error.is_none());
    assert!(crate::cookies::cache::forget(&session).is_ok());
    assert!(!crate::cookies::cache::has_valid(&session, None));
    app.cookies.status = super::super::CookieStatus::Unknown;
    app.reload_cookie_status(&ctx);
    assert_eq!(app.cookies.status, super::super::CookieStatus::Checking);
    settle(|| {
        app.poll_cookie_check();
        app.cookies.check.is_none()
    });
    assert_eq!(app.cookies.status, super::super::CookieStatus::NotConnected);
    assert!(crate::cookies::cache::store(&session, SYNTHETIC_COOKIES, None).is_ok());
    let popup_size = Vec2::new(760.0, 560.0);
    let mut popup_app = FeedlessApp {
        page: Page::Feed,
        session_path: Some(session.clone()),
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    signed_in(&mut popup_app);
    let mut output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut popup_app, popup_size, vec![]);
        popup_app.cookies.status == super::super::CookieStatus::SavedSession
    });
    assert_eq!(
        popup_app.cookies.status,
        super::super::CookieStatus::SavedSession
    );
    assert!(has_text(&output, "Connection via saved session"));
    let _ = popup_click_label(&ctx, &mut popup_app, popup_size, &output, "Continue");
    assert!(popup_app.preferences.cookie_setup_completed);
    assert!(!popup_app.cookie_popup_open());
    assert!(crate::cookies::cache::forget(&session).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn settings_cookies_show_only_status_and_reconnect() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let mut app = settings_app(&ctx, 2);
    signed_in(&mut app);
    app.cookies.status = super::super::CookieStatus::Connected;
    let size = Vec2::new(1100.0, 1000.0);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "YouTube cookies"));
    assert!(has_text(&output, "Connected"));
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.fill == Color32::from_rgb(46, 158, 98)
    )));
    assert!(has_text(&output, "Re-connect browser"));
    for absent in [
        "Default browser",
        "Connected browser",
        "Cookies file",
        "No cookies (public videos)",
        "Remember this browser session on this PC",
        "Forget saved session",
        "Connect browser…",
    ] {
        assert!(
            !has_text(&output, absent),
            "unexpected cookie input {absent}"
        );
    }
    app.cookies.status = super::super::CookieStatus::NotConnected;
    app.cookies.check_error = Some("synthetic detail".into());
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    assert!(has_text(&output, "Not connected"));
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Circle(circle) if circle.radius == 7.0 && circle.stroke.color == ctx.style().visuals.error_fg_color
    )));
    assert!(output_contains(&output, "synthetic detail"));
    settings_frame(&ctx, &mut app, size, vec![]);
    let refresh = cookie_refresh(&ctx);
    assert_eq!(refresh.rect.size(), Vec2::splat(24.0));
    assert!(fully_visible(&refresh));
    settings_click(&ctx, &mut app, refresh.rect.center());
    assert_eq!(app.cookies.status, super::super::CookieStatus::Checking);
    let _ = settings_frame(&ctx, &mut app, size, vec![]);
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    let text = header_text(&output, "Re-connect browser");
    let point = text.pos + text.galley.rect.center().to_vec2();
    settings_click(&ctx, &mut app, point);
    assert!(app.cookies.popup_forced);
    assert!(app.cookie_popup_open());
}

#[cfg(windows)]
#[test]
fn reconnect_popup_can_be_closed_after_setup_completed() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp {
        page: Page::Feed,
        services: Services {
            cookie_checker: Some(Arc::new(cookie_check_failed)),
            ..Default::default()
        },
        ..Default::default()
    };
    app.preferences.cookie_setup_completed = true;
    app.cookies.popup_forced = true;
    signed_in(&mut app);
    assert!(app.cookie_popup_open());
    let mut output = popup_frame(&ctx, &mut app, size, vec![]);
    settle(|| {
        output = popup_frame(&ctx, &mut app, size, vec![]);
        matches!(
            app.cookies.status,
            super::super::CookieStatus::NotConnected | super::super::CookieStatus::SavedSession
        )
    });
    assert!(has_text(&output, "Connect your browser"));
    let _ = popup_click_label(&ctx, &mut app, size, &output, "Close");
    assert!(!app.cookies.popup_forced);
    assert!(!app.cookie_popup_open());
    assert!(app.preferences.cookie_setup_completed);
    let output = popup_frame(&ctx, &mut app, size, vec![]);
    assert!(!has_text(&output, "Connect your browser"));
}

#[cfg(windows)]
#[test]
fn cookie_popup_over_settings_dims_the_settings_window() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let mut app = settings_app(&ctx, 2);
    app.playback = Some(playing_state(synthetic_video("playing")));
    app.cookies.status = super::super::CookieStatus::NotConnected;
    app.cookies.popup_forced = true;
    signed_in(&mut app);
    let mut output = None;
    for _ in 0..25 {
        output = Some(ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
                ..Default::default()
            },
            |ctx| {
                app.header(ctx);
                app.central_panel(ctx);
                app.settings_popup(ctx);
                app.cookie_setup_popup(ctx);
            },
        ));
    }
    let output = output.unwrap();
    assert!(app.settings_open && app.cookie_popup_open());
    assert!(app.playing().is_some(), "popup must not close the player");
    assert!(app.modal_visible() && app.popup_visible());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let backdrops: Vec<_> = output
        .shapes
        .iter()
        .enumerate()
        .filter_map(|(index, shape)| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill.r() == 0
                    && rect.fill.g() == 0
                    && rect.fill.b() == 0
                    && rect.fill.a() > 0
                    && rect.rect == screen =>
            {
                Some(index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(backdrops.len(), 2, "one backdrop per modal level");
    let text_index = |label: &str| {
        output
            .shapes
            .iter()
            .position(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let settings_title = text_index("Settings");
    let cookie_title = text_index("Connect your browser");
    assert!(
        backdrops[0] < settings_title && settings_title < backdrops[1],
        "raised backdrop must paint over the settings window"
    );
    assert!(
        backdrops[1] < cookie_title,
        "cookie window sits over its backdrop"
    );
}
