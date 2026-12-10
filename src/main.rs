#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app::{FeedlessApp, HEADER_HEIGHT};
use eframe::egui;

mod app;
mod auth;
#[cfg(any(windows, test))]
mod cookie_bridge;
#[cfg(windows)]
mod cookie_cache;
mod images;
mod model;
mod playback;
#[cfg(target_os = "windows")]
mod player;
mod private;
mod process;
mod rss;
mod storage;
mod stream;
mod theme;
mod youtube;

fn main() -> eframe::Result {
    #[cfg(windows)]
    if let Some(result) = cookie_bridge::startup() {
        if result.is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    let playback = if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--player")
    {
        Some(playback::read_startup().map_err(|error| eframe::Error::AppCreation(error.into()))?)
    } else {
        None
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 560.0 + HEADER_HEIGHT])
            .with_title("Feedless")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("bundled window icon"),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "Feedless",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "windows")]
            if let Some(playback) = playback {
                return Ok(Box::new(FeedlessApp::for_player(cc, playback)));
            }
            Ok(Box::new(FeedlessApp::new(cc)))
        }),
    )
}
