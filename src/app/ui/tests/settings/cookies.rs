use super::*;

#[cfg(windows)]
use crate::app::SessionKind;

#[cfg(windows)]
#[test]
fn settings_cookies_show_status_refresh_and_sign_in() {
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
    assert!(has_text(&output, "Sign in to YouTube"));
    for absent in [
        "Default browser",
        "Connected browser",
        "Cookies file",
        "No cookies (public videos)",
        "Remember this browser session on this PC",
        "Forget saved session",
        "Connect browser…",
        "Re-connect browser",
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
    let output = settings_frame(&ctx, &mut app, size, vec![]);
    let text = header_text(&output, "Sign in to YouTube");
    let point = text.pos + text.galley.rect.center().to_vec2();
    settings_click(&ctx, &mut app, point);
    assert!(app.session_visible());
    assert_eq!(
        app.cookies.session.as_ref().map(|session| session.kind),
        Some(SessionKind::Connect)
    );
}

#[cfg(windows)]
#[test]
fn connect_popup_blocks_the_app_and_cancels_cleanly() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp {
        page: Page::Feed,
        ..Default::default()
    };
    signed_in(&mut app);
    app.begin_session(SessionKind::Connect, crate::cookies::session::HOME, None);
    assert!(app.session_visible());
    assert!(app.modal_visible() && app.popup_visible());
    let mut output = None;
    for _ in 0..25 {
        output = Some(session_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(has_text(&output, "Sign in to YouTube"));
    assert!(output_contains(
        &output,
        "Complete sign-in in the browser window to enable playback."
    ));
    assert!(has_text(&output, "Cancel"));
    let _ = session_frame(&ctx, &mut app, size, key_press(egui::Key::Escape));
    assert!(app.session_visible());
    app.cookies.session.as_mut().unwrap().error = Some("synthetic sign-in detail".into());
    let mut output = None;
    for _ in 0..3 {
        output = Some(session_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(output_contains(&output, "synthetic sign-in detail"));
    let _ = session_click_label(&ctx, &mut app, size, &output, "Cancel");
    assert!(!app.session_visible());
    assert!(!app.modal_visible());
    let output = session_frame(&ctx, &mut app, size, vec![]);
    assert!(!output_contains(&output, "synthetic sign-in detail"));
}

#[cfg(windows)]
#[test]
fn login_popup_explains_the_single_sign_in() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 560.0);
    let mut app = FeedlessApp::default();
    app.begin_session(
        SessionKind::Login,
        "https://accounts.google.com/o/oauth2/v2/auth",
        None,
    );
    let mut output = None;
    for _ in 0..25 {
        output = Some(session_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(has_text(&output, "Sign in with Google"));
    assert!(output_contains(
        &output,
        "Complete sign-in in the browser window to load your feed and YouTube playback."
    ));
    assert!(has_text(&output, "Cancel"));
}

#[cfg(windows)]
#[test]
fn login_popup_copies_the_pending_google_sign_in_link() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(760.0, 560.0);
    let url = "https://accounts.google.com/o/oauth2/v2/auth?client_id=synthetic&state=synthetic";
    let mut app = FeedlessApp {
        work: Work {
            active: Some(ActiveJob::Login),
            login_url: Some(url.into()),
            ..Default::default()
        },
        ..Default::default()
    };
    app.begin_session(SessionKind::Login, url, None);
    let mut output = None;
    for _ in 0..25 {
        output = Some(session_frame(&ctx, &mut app, size, vec![]));
    }
    let output = output.unwrap();
    assert!(has_text(&output, "Copy Google sign-in link"));
    let output = session_click_label(&ctx, &mut app, size, &output, "Copy Google sign-in link");
    assert_eq!(output.platform_output.copied_text, url);
}

#[cfg(windows)]
#[test]
fn sign_in_popup_over_settings_dims_the_settings_window() {
    let ctx = egui::Context::default();
    apply_theme(&ctx);
    let size = Vec2::new(1100.0, 760.0);
    let mut app = settings_app(&ctx, 2);
    app.playback = Some(playing_state(synthetic_video("playing")));
    app.cookies.status = super::super::CookieStatus::NotConnected;
    signed_in(&mut app);
    app.begin_session(SessionKind::Connect, crate::cookies::session::HOME, None);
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
                app.session_popup(ctx);
            },
        ));
    }
    let output = output.unwrap();
    assert!(app.settings_open && app.session_visible());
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
    let cookie_title = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.job.text.contains("browser window"))
        })
        .expect("session popup copy");
    assert!(
        backdrops[0] < settings_title && settings_title < backdrops[1],
        "raised backdrop must paint over the settings window"
    );
    assert!(
        backdrops[1] < cookie_title,
        "cookie window sits over its backdrop"
    );
}
