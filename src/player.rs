use crate::theme::Palette;
use anyhow::{bail, Result};
use egui::Rect;
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc, Mutex,
};
use url::Url;
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtWindows,
};

const PLAYBACK_ERROR: &str = "Playback failed. Retry playback.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Message {
    Refresh,
    Fullscreen(bool),
    Error,
    Progress(u64, u64),
}

pub struct Player {
    view: WebView,
    refresh_requested: Arc<AtomicBool>,
    fullscreen_requested: Arc<AtomicU8>,
    error: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<(u64, u64)>>>,
    bounds: Rect,
    zoom: f32,
    visible: bool,
}

impl Player {
    pub fn new(
        frame: &eframe::Frame,
        ctx: &egui::Context,
        page_url: &str,
        bounds: Rect,
        palette: &Palette,
    ) -> Result<Self> {
        let trusted = trusted_page(page_url)?;
        let navigation = trusted.clone();
        let refresh_requested = Arc::new(AtomicBool::new(false));
        let fullscreen_requested = Arc::new(AtomicU8::new(0));
        let error = Arc::new(AtomicBool::new(false));
        let refresh = refresh_requested.clone();
        let fullscreen = fullscreen_requested.clone();
        let failed = error.clone();
        let progress = Arc::new(Mutex::new(None::<(u64, u64)>));
        let reported = progress.clone();
        let repaint = ctx.clone();
        let view = WebViewBuilder::new()
            .with_url(page_url)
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
            .with_navigation_handler(move |url| same_document(&navigation, &url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                let Some(message) =
                    ipc_message(&trusted, &request.uri().to_string(), request.body())
                else {
                    return;
                };
                match message {
                    Message::Refresh => refresh.store(true, Ordering::Relaxed),
                    Message::Fullscreen(value) => {
                        fullscreen.store(if value { 2 } else { 1 }, Ordering::Relaxed);
                    }
                    Message::Error => failed.store(true, Ordering::Relaxed),
                    Message::Progress(position, duration) => {
                        if let Ok(mut slot) = reported.lock() {
                            *slot = Some((position, duration));
                        }
                    }
                }
                repaint.request_repaint();
            })
            .build_as_child(frame)
            .map_err(|_| anyhow::anyhow!("Cannot open the playback window"))?;
        Ok(Self {
            view,
            refresh_requested,
            fullscreen_requested,
            error,
            progress,
            bounds,
            zoom: ctx.zoom_factor(),
            visible: true,
        })
    }

    pub fn take_refresh_request(&self) -> bool {
        self.refresh_requested.swap(false, Ordering::Relaxed)
    }

    pub fn take_fullscreen_request(&self) -> Option<bool> {
        match self.fullscreen_requested.swap(0, Ordering::Relaxed) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.error
            .swap(false, Ordering::Relaxed)
            .then(|| PLAYBACK_ERROR.to_owned())
    }

    pub fn take_progress(&self) -> Option<(u64, u64)> {
        self.progress.lock().ok().and_then(|mut slot| slot.take())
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

fn trusted_page(input: &str) -> Result<Url> {
    let invalid = || anyhow::anyhow!("Invalid local playback address");
    if input.len() > 128 {
        return Err(invalid());
    }
    let url = Url::parse(input).map_err(|_| invalid())?;
    let token = url
        .path()
        .strip_prefix('/')
        .and_then(|p| p.strip_suffix('/'));
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || !matches!(url.port(), Some(1..=65535))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str() != input
        || !token.is_some_and(|t| t.len() == 40 && t.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        bail!("Invalid local playback address");
    }
    Ok(url)
}

fn same_document(trusted: &Url, input: &str) -> bool {
    if input.len() > 256 {
        return false;
    }
    let Ok(mut url) = Url::parse(input) else {
        return false;
    };
    url.set_fragment(None);
    url == *trusted
}

fn ipc_message(trusted: &Url, source: &str, body: &str) -> Option<Message> {
    if body.len() > 32 || !same_document(trusted, source) {
        return None;
    }
    match body {
        "feedless:refresh-feed" => Some(Message::Refresh),
        "feedless:fullscreen:true" => Some(Message::Fullscreen(true)),
        "feedless:fullscreen:false" => Some(Message::Fullscreen(false)),
        "feedless:playback-error" => Some(Message::Error),
        _ => progress_message(body),
    }
}

fn progress_message(body: &str) -> Option<Message> {
    let fields: Vec<&str> = body
        .strip_prefix("feedless:progress:")?
        .split(':')
        .collect();
    let [position, duration] = fields.as_slice() else {
        return None;
    };
    let parse = |value: &str| -> Option<u64> {
        if value.is_empty() || value.len() > 10 || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        value.parse().ok()
    };
    Some(Message::Progress(parse(position)?, parse(duration)?))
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

    const PAGE: &str = "http://127.0.0.1:54321/abcdefghijklmnopqrstuvwxyz0123456789ABCD/";

    #[test]
    fn only_canonical_token_loopback_pages_are_trusted() {
        assert!(trusted_page(PAGE).is_ok());
        for input in [
            PAGE.replace("http:", "https:"),
            PAGE.replace("127.0.0.1", "localhost"),
            PAGE.replace("127.0.0.1", "127.1"),
            PAGE.replace("127.0.0.1", "user@127.0.0.1"),
            PAGE.replace(":54321", ":0"),
            PAGE.replace(":54321", ""),
            PAGE.replace("ABCD/", "ABC_/"),
            PAGE.replace("ABCD/", "ABCD/video"),
            format!("{PAGE}?x=1"),
            format!("{PAGE}#x"),
            format!(" {PAGE}"),
        ] {
            assert!(trusted_page(&input).is_err());
        }
    }

    #[test]
    fn navigation_and_ipc_are_confined_to_the_document() {
        let trusted = trusted_page(PAGE).unwrap();
        assert!(same_document(&trusted, &format!("{PAGE}#controls")));
        for source in [
            "https://example.com",
            "about:blank",
            "http://127.0.0.1:54321/",
        ] {
            assert!(!same_document(&trusted, source));
            assert_eq!(ipc_message(&trusted, source, "feedless:refresh-feed"), None);
        }
        assert!(!same_document(&trusted, &format!("{PAGE}video")));
        for (body, expected) in [
            ("feedless:refresh-feed", Message::Refresh),
            ("feedless:fullscreen:true", Message::Fullscreen(true)),
            ("feedless:fullscreen:false", Message::Fullscreen(false)),
            ("feedless:playback-error", Message::Error),
            ("feedless:progress:123:456", Message::Progress(123, 456)),
        ] {
            assert_eq!(ipc_message(&trusted, PAGE, body), Some(expected));
            assert_eq!(ipc_message(&trusted, PAGE, &format!("{body}\n")), None);
        }
        for body in [
            "",
            "feedless:fullscreen:1",
            "{\"error\":\"secret\"}",
            "feedless:progress:123",
            "feedless:progress:123:456:789",
            "feedless:progress:-1:456",
            "feedless:progress:1.5:456",
            "feedless:progress:99999999999:456",
        ] {
            assert_eq!(ipc_message(&trusted, PAGE, body), None);
        }
        assert_eq!(ipc_message(&trusted, PAGE, &"x".repeat(1024)), None);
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
