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
mod logging;
mod model;
#[cfg(target_os = "windows")]
mod player;
mod presence;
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
    logging::init();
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
        Box::new(move |cc| Ok(Box::new(FeedlessApp::new(cc)))),
    )
}
