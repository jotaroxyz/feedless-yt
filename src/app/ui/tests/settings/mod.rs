use super::support::*;

#[cfg(windows)]
fn session_frame(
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
            app.poll_session(ctx);
            app.session_popup(ctx);
        },
    )
}

#[cfg(windows)]
fn session_click_label(
    ctx: &egui::Context,
    app: &mut FeedlessApp,
    size: Vec2,
    output: &egui::FullOutput,
    label: &str,
) -> egui::FullOutput {
    let mut owned = session_frame(ctx, app, size, vec![]);
    let mut current = output;
    for _ in 0..3 {
        let point = header_text(current, label).pos
            + header_text(current, label).galley.rect.center().to_vec2();
        owned = session_frame(ctx, app, size, vec![egui::Event::PointerMoved(point)]);
        current = &owned;
    }
    let point =
        header_text(&owned, label).pos + header_text(&owned, label).galley.rect.center().to_vec2();
    let mut clicked = None;
    for pressed in [true, false] {
        clicked = Some(session_frame(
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
