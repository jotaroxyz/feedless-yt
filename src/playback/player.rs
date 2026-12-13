use crate::design::theme::Palette;
use anyhow::{bail, Result};
use egui::Rect;
use std::sync::mpsc;
use url::Url;
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
};

/// fixed user-facing playback failure; never carries page text.
pub const PLAYBACK_ERROR: &str = "Playback failed. Retry playback.";

/// player IPC messages, wire version 1 (unchanged wire strings).
///
/// page -> Rust travels as `feedless:...` strings through
/// `window.ipc.postMessage` (see player.html); Rust -> page travels as
/// `window.feedlessSet*` scripts evaluated on the view. `decode` parses
/// page -> Rust bodies once into typed variants; `encode` is the single
/// construction site for both directions. `SetFullscreen`/`SetPopupPaused`
/// are Rust-originated only and are never produced by `decode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayerMessage {
    Refresh,
    Fullscreen(bool),
    Error,
    Progress {
        position: u64,
        duration: u64,
        playing: bool,
    },
    Volume(u8),
    SetFullscreen(bool),
    SetPopupPaused(bool),
}

impl PlayerMessage {
    /// current wire version; version 1 carries no version bytes on the wire.
    const VERSION: u8 = 1;
    const MAX_WIRE_LEN: usize = 48;
    const REFRESH: &'static str = "feedless:refresh-feed";
    const ERROR_WIRE: &'static str = "feedless:playback-error";
    const FULLSCREEN_TRUE: &'static str = "feedless:fullscreen:true";
    const FULLSCREEN_FALSE: &'static str = "feedless:fullscreen:false";
    const PROGRESS_PREFIX: &'static str = "feedless:progress:";
    const VOLUME_PREFIX: &'static str = "feedless:volume:";

    fn decode(body: &str) -> Option<Self> {
        Self::decode_versioned(Self::VERSION, body)
    }

    fn decode_versioned(version: u8, body: &str) -> Option<Self> {
        match version {
            Self::VERSION => Self::decode_v1(body),
            _ => None,
        }
    }

    fn decode_v1(body: &str) -> Option<Self> {
        if body.len() > Self::MAX_WIRE_LEN {
            return None;
        }
        Some(match body {
            Self::REFRESH => Self::Refresh,
            Self::FULLSCREEN_TRUE => Self::Fullscreen(true),
            Self::FULLSCREEN_FALSE => Self::Fullscreen(false),
            Self::ERROR_WIRE => Self::Error,
            _ => return Self::progress(body).or_else(|| Self::volume(body)),
        })
    }

    fn progress(body: &str) -> Option<Self> {
        let fields: Vec<&str> = body
            .strip_prefix(Self::PROGRESS_PREFIX)?
            .split(':')
            .collect();
        let (position, duration, playing) = match fields.as_slice() {
            // the flagless form is accepted for compatibility; `encode`
            // always emits the canonical flagged form the page sends.
            [position, duration] => (position, duration, true),
            [position, duration, flag] => match *flag {
                "1" => (position, duration, true),
                "0" => (position, duration, false),
                _ => return None,
            },
            _ => return None,
        };
        let parse = |value: &str| -> Option<u64> {
            if value.is_empty()
                || value.len() > 10
                || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            value.parse().ok()
        };
        Some(Self::Progress {
            position: parse(position)?,
            duration: parse(duration)?,
            playing,
        })
    }

    fn volume(body: &str) -> Option<Self> {
        let value = body.strip_prefix(Self::VOLUME_PREFIX)?;
        if value.is_empty() || value.len() > 3 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u16 = value.parse().ok()?;
        (value <= 100).then_some(Self::Volume(value as u8))
    }

    fn encode(&self) -> String {
        match self {
            Self::Refresh => Self::REFRESH.to_owned(),
            Self::Fullscreen(true) => Self::FULLSCREEN_TRUE.to_owned(),
            Self::Fullscreen(false) => Self::FULLSCREEN_FALSE.to_owned(),
            Self::Error => Self::ERROR_WIRE.to_owned(),
            Self::Progress {
                position,
                duration,
                playing,
            } => format!(
                "{}{position}:{duration}:{}",
                Self::PROGRESS_PREFIX,
                u8::from(*playing)
            ),
            Self::Volume(value) => format!("{}{value}", Self::VOLUME_PREFIX),
            Self::SetFullscreen(value) => {
                format!("window.feedlessSetFullscreen && window.feedlessSetFullscreen({value})")
            }
            Self::SetPopupPaused(value) => {
                format!("window.feedlessSetPopupPaused && window.feedlessSetPopupPaused({value})")
            }
        }
    }
}

/// one report from the page, in IPC order; the IPC handler is the only
/// producer and `Player::drain_events` the only consumer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerEvent {
    Refresh,
    Fullscreen(bool),
    PlaybackError,
    Progress {
        position: u64,
        duration: u64,
        playing: bool,
    },
    Volume(u8),
}

pub struct Player {
    view: WebView,
    events: mpsc::Receiver<PlayerEvent>,
    bounds: Rect,
    clip: Rect,
    zoom: f32,
    excluded: Option<Rect>,
    popup_paused: bool,
}

impl Player {
    pub fn new(
        frame: &eframe::Frame,
        ctx: &egui::Context,
        page_url: &str,
        bounds: Rect,
        clip: Rect,
        palette: &Palette,
    ) -> Result<Self> {
        let trusted = trusted_page(page_url)?;
        let navigation = trusted.clone();
        let (reports, events) = mpsc::channel();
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
            .with_initialization_script(
                "window.__feedlessPopupPaused=false;window.feedlessSetPopupPaused=v=>{window.__feedlessPopupPaused=v;if(window.__feedlessOnPopupPaused)window.__feedlessOnPopupPaused(v);};",
            )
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
                let event = match message {
                    PlayerMessage::Refresh => PlayerEvent::Refresh,
                    PlayerMessage::Fullscreen(value) => PlayerEvent::Fullscreen(value),
                    PlayerMessage::Error => PlayerEvent::PlaybackError,
                    PlayerMessage::Progress {
                        position,
                        duration,
                        playing,
                    } => PlayerEvent::Progress {
                        position,
                        duration,
                        playing,
                    },
                    PlayerMessage::Volume(value) => PlayerEvent::Volume(value),
                    // Rust-originated variants; `decode` never yields these.
                    PlayerMessage::SetFullscreen(_) | PlayerMessage::SetPopupPaused(_) => return,
                };
                let _ = reports.send(event);
                repaint.request_repaint();
            })
            .build_as_child(frame)
            .map_err(|_| anyhow::anyhow!("Cannot open the playback window"))?;
        let player = Self {
            view,
            events,
            bounds,
            clip,
            zoom: ctx.zoom_factor(),
            excluded: None,
            popup_paused: false,
        };
        player.apply_clip(bounds, clip, ctx.zoom_factor(), None)?;
        Ok(player)
    }

    /// everything the page reported since the last pass, in IPC order.
    pub fn drain_events(&self) -> Vec<PlayerEvent> {
        self.events.try_iter().collect()
    }

    pub fn set_fullscreen(&self, value: bool) -> Result<()> {
        self.view
            .evaluate_script(&PlayerMessage::SetFullscreen(value).encode())
            .map_err(|_| anyhow::anyhow!("Cannot sync player fullscreen"))
    }

    pub fn set_bounds(
        &mut self,
        bounds: Rect,
        clip: Rect,
        zoom: f32,
        excluded: Option<Rect>,
    ) -> Result<()> {
        if self.bounds != bounds
            || self.clip != clip
            || self.zoom != zoom
            || self.excluded != excluded
        {
            self.view.set_bounds(logical_bounds(bounds, zoom))?;
            self.apply_clip(bounds, clip, zoom, excluded)?;
            self.bounds = bounds;
            self.clip = clip;
            self.zoom = zoom;
            self.excluded = excluded;
        }
        Ok(())
    }

    /// pause/resume the media for an app popup; never hides the window,
    /// so an occluded/hidden WebView cannot interrupt playback.
    pub fn set_popup_paused(&mut self, value: bool) -> Result<()> {
        if self.popup_paused == value {
            return Ok(());
        }
        self.view
            .evaluate_script(&PlayerMessage::SetPopupPaused(value).encode())
            .map_err(|_| anyhow::anyhow!("Cannot sync player popup pause"))?;
        self.popup_paused = value;
        Ok(())
    }

    fn apply_clip(
        &self,
        bounds: Rect,
        clip: Rect,
        zoom: f32,
        excluded: Option<Rect>,
    ) -> Result<()> {
        // egui clips by repainting; the native child is only clipped by the
        // parent window, so region-clip it to the visible content area,
        // minus any popup rect it would otherwise paint over. the region
        // uses physical pixels relative to the view origin.
        let hwnd = self.view.hwnd().0;
        let scale = unsafe {
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
            if dpi == 0 {
                1.0
            } else {
                f64::from(dpi) / 96.0
            }
        };
        let mut pieces = visible_pieces(bounds, clip, excluded)
            .into_iter()
            .map(|piece| {
                region_rect(
                    logical_bounds(bounds, zoom),
                    logical_bounds(piece, zoom),
                    scale,
                )
            });
        let region = match pieces.next() {
            Some((x1, y1, x2, y2)) => unsafe {
                windows_sys::Win32::Graphics::Gdi::CreateRectRgn(x1, y1, x2, y2)
            },
            None => unsafe { windows_sys::Win32::Graphics::Gdi::CreateRectRgn(0, 0, 0, 0) },
        };
        if region.is_null() {
            bail!("Cannot clip the playback window");
        }
        for (x1, y1, x2, y2) in pieces {
            let piece = unsafe { windows_sys::Win32::Graphics::Gdi::CreateRectRgn(x1, y1, x2, y2) };
            if piece.is_null() {
                unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(region) };
                bail!("Cannot clip the playback window");
            }
            let combined = unsafe {
                windows_sys::Win32::Graphics::Gdi::CombineRgn(
                    region,
                    region,
                    piece,
                    windows_sys::Win32::Graphics::Gdi::RGN_OR,
                )
            };
            unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(piece) };
            if combined == 0 {
                unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(region) };
                bail!("Cannot clip the playback window");
            }
        }
        let applied = unsafe { windows_sys::Win32::Graphics::Gdi::SetWindowRgn(hwnd, region, 1) };
        if applied == 0 {
            unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(region) };
            bail!("Cannot clip the playback window");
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

fn ipc_message(trusted: &Url, source: &str, body: &str) -> Option<PlayerMessage> {
    if !same_document(trusted, source) {
        return None;
    }
    PlayerMessage::decode(body)
}

fn logical_xy(rect: wry::Rect) -> (f64, f64, f64, f64) {
    let (x, y) = match rect.position {
        wry::dpi::Position::Logical(position) => (position.x, position.y),
        wry::dpi::Position::Physical(position) => (f64::from(position.x), f64::from(position.y)),
    };
    let (width, height) = match rect.size {
        wry::dpi::Size::Logical(size) => (size.width, size.height),
        wry::dpi::Size::Physical(size) => (f64::from(size.width), f64::from(size.height)),
    };
    (x, y, width, height)
}

/// the parts of `bounds ∩ clip` left after subtracting `excluded` (a popup
/// rect): top/bottom strips plus the left/right middles, empty pieces dropped.
fn visible_pieces(view: Rect, clip: Rect, excluded: Option<Rect>) -> Vec<Rect> {
    let visible = view.intersect(clip);
    if visible.width() <= 0.0 || visible.height() <= 0.0 {
        return Vec::new();
    }
    let Some(excluded) = excluded else {
        return vec![visible];
    };
    let hole = visible.intersect(excluded);
    if hole.width() <= 0.0 || hole.height() <= 0.0 {
        return vec![visible];
    }
    let pieces = [
        Rect::from_min_max(visible.min, egui::pos2(visible.max.x, hole.min.y)),
        Rect::from_min_max(egui::pos2(visible.min.x, hole.max.y), visible.max),
        Rect::from_min_max(
            egui::pos2(visible.min.x, hole.min.y),
            egui::pos2(hole.min.x, hole.max.y),
        ),
        Rect::from_min_max(
            egui::pos2(hole.max.x, hole.min.y),
            egui::pos2(visible.max.x, hole.max.y),
        ),
    ];
    pieces
        .into_iter()
        .filter(|piece| piece.width() > 0.0 && piece.height() > 0.0)
        .collect()
}

/// Intersection of the view with the clip rect, in physical pixels relative
/// to the view origin. Empty intersections collapse to a zero-size region.
fn region_rect(view: wry::Rect, clip: wry::Rect, scale: f64) -> (i32, i32, i32, i32) {
    let (vx, vy, vw, vh) = logical_xy(view);
    let (cx, cy, cw, ch) = logical_xy(clip);
    let clamp = |value: f64, max: f64| ((value.clamp(0.0, max.max(0.0))) * scale).round() as i32;
    let x1 = clamp(cx - vx, vw);
    let y1 = clamp(cy - vy, vh);
    let x2 = clamp(cx + cw - vx, vw).max(x1);
    let y2 = clamp(cy + ch - vy, vh).max(y1);
    (x1, y1, x2, y2)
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
            ("feedless:refresh-feed", PlayerMessage::Refresh),
            ("feedless:fullscreen:true", PlayerMessage::Fullscreen(true)),
            (
                "feedless:fullscreen:false",
                PlayerMessage::Fullscreen(false),
            ),
            ("feedless:playback-error", PlayerMessage::Error),
            (
                "feedless:progress:123:456",
                PlayerMessage::Progress {
                    position: 123,
                    duration: 456,
                    playing: true,
                },
            ),
            (
                "feedless:progress:123:456:1",
                PlayerMessage::Progress {
                    position: 123,
                    duration: 456,
                    playing: true,
                },
            ),
            (
                "feedless:progress:123:456:0",
                PlayerMessage::Progress {
                    position: 123,
                    duration: 456,
                    playing: false,
                },
            ),
            ("feedless:volume:0", PlayerMessage::Volume(0)),
            ("feedless:volume:42", PlayerMessage::Volume(42)),
            ("feedless:volume:100", PlayerMessage::Volume(100)),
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
            "feedless:progress:123:456:2",
            "feedless:progress:123:456:",
            "feedless:progress:-1:456",
            "feedless:progress:1.5:456",
            "feedless:progress:99999999999:456",
            "feedless:volume:101",
            "feedless:volume:-1",
            "feedless:volume:1.5",
            "feedless:volume:",
        ] {
            assert_eq!(ipc_message(&trusted, PAGE, body), None);
        }
        assert_eq!(ipc_message(&trusted, PAGE, &"x".repeat(1024)), None);
    }

    #[test]
    fn player_message_encode_round_trips_the_v1_wire_format() {
        for message in [
            PlayerMessage::Refresh,
            PlayerMessage::Fullscreen(true),
            PlayerMessage::Fullscreen(false),
            PlayerMessage::Error,
            PlayerMessage::Progress {
                position: 123,
                duration: 456,
                playing: true,
            },
            PlayerMessage::Progress {
                position: 123,
                duration: 456,
                playing: false,
            },
            PlayerMessage::Volume(0),
            PlayerMessage::Volume(42),
            PlayerMessage::Volume(100),
        ] {
            assert_eq!(PlayerMessage::decode(&message.encode()), Some(message));
        }
        // canonical encodings are byte-identical to the strings the page sends.
        assert_eq!(PlayerMessage::Refresh.encode(), "feedless:refresh-feed");
        assert_eq!(
            PlayerMessage::Fullscreen(true).encode(),
            "feedless:fullscreen:true"
        );
        assert_eq!(
            PlayerMessage::Fullscreen(false).encode(),
            "feedless:fullscreen:false"
        );
        assert_eq!(PlayerMessage::Error.encode(), "feedless:playback-error");
        assert_eq!(
            PlayerMessage::Progress {
                position: 123,
                duration: 456,
                playing: false,
            }
            .encode(),
            "feedless:progress:123:456:0"
        );
        assert_eq!(PlayerMessage::Volume(42).encode(), "feedless:volume:42");
        // the legacy flagless progress form decodes as playing and
        // re-encodes in the canonical flagged form.
        let legacy = PlayerMessage::decode("feedless:progress:123:456").unwrap();
        assert_eq!(legacy.encode(), "feedless:progress:123:456:1");
        // the Rust-originated scripts are unchanged.
        assert_eq!(
            PlayerMessage::SetFullscreen(true).encode(),
            "window.feedlessSetFullscreen && window.feedlessSetFullscreen(true)"
        );
        assert_eq!(
            PlayerMessage::SetFullscreen(false).encode(),
            "window.feedlessSetFullscreen && window.feedlessSetFullscreen(false)"
        );
        assert_eq!(
            PlayerMessage::SetPopupPaused(true).encode(),
            "window.feedlessSetPopupPaused && window.feedlessSetPopupPaused(true)"
        );
        assert_eq!(
            PlayerMessage::SetPopupPaused(false).encode(),
            "window.feedlessSetPopupPaused && window.feedlessSetPopupPaused(false)"
        );
        // unknown future versions are rejected, never partially parsed.
        assert_eq!(PlayerMessage::VERSION, 1);
        assert_eq!(
            PlayerMessage::decode_versioned(2, "feedless:refresh-feed"),
            None
        );
        assert_eq!(
            PlayerMessage::decode_versioned(PlayerMessage::VERSION, "feedless:refresh-feed"),
            Some(PlayerMessage::Refresh)
        );
    }

    #[test]
    fn region_rect_intersects_view_with_clip_in_physical_pixels() {
        let view = Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(640.0, 360.0));
        // clip cuts the top 20 logical units off the view at 125% scaling.
        let clip = Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(1200.0, 600.0));
        assert_eq!(
            region_rect(logical_bounds(view, 1.0), logical_bounds(clip, 1.0), 1.25),
            (0, 25, 800, 450)
        );
        // fully scrolled past the clip: empty region.
        let past = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 60.0));
        let (_, y1, _, y2) = region_rect(logical_bounds(view, 1.0), logical_bounds(past, 1.0), 1.0);
        assert_eq!(y2, y1);
        assert_eq!(y1, 0);
    }

    #[test]
    fn visible_pieces_subtract_a_popup_rect() {
        let view = Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(640.0, 360.0));
        let clip = Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(1200.0, 600.0));
        // visible is (100,100)-(740,440); no exclusion keeps it whole.
        assert_eq!(
            visible_pieces(view, clip, None),
            vec![Rect::from_min_max(
                egui::pos2(100.0, 100.0),
                egui::pos2(740.0, 440.0)
            )]
        );
        // a centered popup leaves four strips around it.
        let hole = Rect::from_min_max(egui::pos2(300.0, 200.0), egui::pos2(500.0, 300.0));
        assert_eq!(
            visible_pieces(view, clip, Some(hole)),
            vec![
                Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(740.0, 200.0)),
                Rect::from_min_max(egui::pos2(100.0, 300.0), egui::pos2(740.0, 440.0)),
                Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(300.0, 300.0)),
                Rect::from_min_max(egui::pos2(500.0, 200.0), egui::pos2(740.0, 300.0)),
            ]
        );
        // a popup covering the whole visible area leaves nothing;
        // a disjoint popup changes nothing.
        assert!(visible_pieces(view, clip, Some(Rect::EVERYTHING)).is_empty());
        let disjoint = Rect::from_min_max(egui::pos2(900.0, 500.0), egui::pos2(1000.0, 560.0));
        assert_eq!(visible_pieces(view, clip, Some(disjoint)).len(), 1);
        // a popup hanging over the top edge drops the top strip.
        let overhang = Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(640.0, 180.0));
        assert_eq!(
            visible_pieces(view, clip, Some(overhang)),
            vec![Rect::from_min_max(
                egui::pos2(100.0, 180.0),
                egui::pos2(740.0, 440.0)
            )]
        );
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
