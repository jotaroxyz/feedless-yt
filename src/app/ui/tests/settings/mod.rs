use super::support::*;

#[cfg(windows)]
const SETTLE_FRAMES: usize = 200;
#[cfg(windows)]
const SETTLE_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(windows)]
fn settle(mut pass: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + SETTLE_BUDGET;
    let mut passes = 0;
    loop {
        passes += 1;
        if pass() {
            return;
        }
        if passes >= SETTLE_FRAMES && std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::yield_now();
    }
}

#[cfg(windows)]
const SYNTHETIC_COOKIES: &[u8] =
    b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n";

#[cfg(windows)]
fn cookie_check_failed(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, crate::cookies::bridge::Failure> {
    Err(crate::cookies::bridge::Failure::Disconnected)
}

#[cfg(windows)]
fn cookie_check_ok(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, crate::cookies::bridge::Failure> {
    Ok(SYNTHETIC_COOKIES.to_vec())
}

#[cfg(windows)]
fn cookie_refresh_none(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
    Ok(None)
}

#[cfg(windows)]
fn cookie_refresh_snapshot(
    _: &std::sync::atomic::AtomicBool,
) -> Result<Option<Vec<u8>>, crate::cookies::bridge::Failure> {
    Ok(Some(SYNTHETIC_COOKIES.to_vec()))
}

#[cfg(windows)]
fn popup_frame(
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
            app.poll_cookie_check();
            app.cookie_setup_popup(ctx);
        },
    )
}

#[cfg(windows)]
fn popup_click_label(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    output: &egui::FullOutput,
    label: &str,
) -> egui::FullOutput {
    let mut owned = popup_frame(ctx, app, size, vec![]);
    let mut current = output;
    for _ in 0..3 {
        let point = header_text(current, label).pos
            + header_text(current, label).galley.rect.center().to_vec2();
        owned = popup_frame(ctx, app, size, vec![egui::Event::PointerMoved(point)]);
        current = &owned;
    }
    let point =
        header_text(&owned, label).pos + header_text(&owned, label).galley.rect.center().to_vec2();
    let mut clicked = None;
    for pressed in [true, false] {
        clicked = Some(popup_frame(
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

#[cfg(windows)]
fn output_contains(output: &egui::FullOutput, needle: &str) -> bool {
    output.shapes.iter().any(|shape| {
        matches!(
            &shape.shape,
            egui::Shape::Text(text) if text.galley.job.text.contains(needle)
        )
    })
}

mod cookies;
mod interaction;
mod layout;
mod motion;
mod theme;
