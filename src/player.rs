use crate::{model::validate_video_id, theme::Palette};
use anyhow::Result;
use egui::Rect;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    WebView, WebViewBuilder, WebViewBuilderExtWindows,
};

const REFRESH_MESSAGE: &str = "feedless:refresh-feed";
const KEY_SCRIPT: &str = r#"
window.addEventListener("keydown", event => {
    if (event.key === "F5") {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat) window.ipc.postMessage("feedless:refresh-feed");
    }
}, true);
"#;

pub struct Player {
    view: WebView,
    refresh_requested: Arc<AtomicBool>,
    bounds: Rect,
    zoom: f32,
    visible: bool,
}

impl Player {
    pub fn new(
        frame: &eframe::Frame,
        ctx: &egui::Context,
        video_id: &str,
        bounds: Rect,
        palette: &Palette,
    ) -> Result<Self> {
        let url = watch_url(video_id)?;
        let refresh_requested = Arc::new(AtomicBool::new(false));
        let refresh = refresh_requested.clone();
        let repaint = ctx.clone();
        let view = WebViewBuilder::new()
            .with_url(url)
            .with_bounds(logical_bounds(bounds, ctx.zoom_factor()))
            .with_background_color((
                palette.background.r(),
                palette.background.g(),
                palette.background.b(),
                255,
            ))
            .with_theme(if palette.dark {
                wry::Theme::Dark
            } else {
                wry::Theme::Light
            })
            .with_incognito(true)
            .with_browser_accelerator_keys(false)
            .with_initialization_script(KEY_SCRIPT)
            .with_ipc_handler(move |request| {
                if is_refresh_message(request.body()) {
                    refresh.store(true, Ordering::Relaxed);
                    repaint.request_repaint();
                }
            })
            .build_as_child(frame)?;
        Ok(Self {
            view,
            refresh_requested,
            bounds,
            zoom: ctx.zoom_factor(),
            visible: true,
        })
    }

    pub fn take_refresh_request(&self) -> bool {
        self.refresh_requested.swap(false, Ordering::Relaxed)
    }

    pub fn set_bounds(&mut self, bounds: Rect, zoom: f32, visible: bool) -> Result<()> {
        if self.bounds != bounds || self.zoom != zoom {
            self.view.set_bounds(logical_bounds(bounds, zoom))?;
            self.bounds = bounds;
            self.zoom = zoom;
        }
        if self.visible != visible {
            self.view.set_visible(visible)?;
            self.visible = visible;
        }
        Ok(())
    }
}

fn watch_url(id: &str) -> Result<String> {
    validate_video_id(id)?;
    Ok(format!("https://www.youtube.com/watch?v={id}"))
}

fn is_refresh_message(message: &str) -> bool {
    message == REFRESH_MESSAGE
}

fn logical_bounds(rect: Rect, zoom: f32) -> wry::Rect {
    // egui points include app zoom; wry logical coordinates include only OS scaling.
    let scale = f64::from(zoom);
    wry::Rect {
        position: LogicalPosition::new(
            f64::from(rect.min.x) * scale,
            f64::from(rect.min.y) * scale,
        )
        .into(),
        size: LogicalSize::new(
            f64::from(rect.width()) * scale,
            f64::from(rect.height()) * scale,
        )
        .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_url_accepts_only_valid_video_ids() {
        assert_eq!(
            watch_url("Abc_-012345").unwrap(),
            "https://www.youtube.com/watch?v=Abc_-012345"
        );
        assert!(watch_url("bad?autoplay=1").is_err());
    }

    #[test]
    fn ipc_accepts_only_the_fixed_refresh_message() {
        assert!(is_refresh_message("feedless:refresh-feed"));
        for message in [
            "F5",
            "feedless:refresh-feed\n",
            "{\"command\":\"logout\"}",
            "https://example.com",
            "",
        ] {
            assert!(!is_refresh_message(message));
        }
        assert!(KEY_SCRIPT.contains(REFRESH_MESSAGE));
        assert!(KEY_SCRIPT.contains("preventDefault()"));
    }

    #[test]
    fn child_bounds_use_logical_units_with_egui_zoom() {
        let rect = Rect::from_min_size(egui::pos2(12.0, 80.0), egui::vec2(640.0, 360.0));
        let bounds = logical_bounds(rect, 1.25);
        assert_eq!(
            bounds.position,
            wry::dpi::Position::Logical(LogicalPosition::new(15.0, 100.0))
        );
        assert_eq!(
            bounds.size,
            wry::dpi::Size::Logical(LogicalSize::new(800.0, 450.0))
        );
    }
}
