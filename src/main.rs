#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use feedless_yt::app::{FeedlessApp, HEADER_HEIGHT};

fn main() -> eframe::Result {
    #[cfg(windows)]
    if let Some(result) = feedless_yt::cookie_bridge_startup() {
        if result.is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    feedless_yt::init_logging();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 560.0 + HEADER_HEIGHT])
            .with_title("FeedlessYT")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("bundled window icon"),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "FeedlessYT",
        options,
        Box::new(move |cc| Ok(Box::new(FeedlessApp::new(cc)))),
    )
}
