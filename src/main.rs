#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app::{FeedlessApp, HEADER_HEIGHT};
use eframe::egui;

mod app;
mod auth;
mod images;
mod model;
#[cfg(target_os = "windows")]
mod player;
mod rss;
mod storage;
mod theme;
mod youtube;

fn main() -> eframe::Result {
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
        Box::new(|cc| Ok(Box::new(FeedlessApp::new(cc)))),
    )
}
