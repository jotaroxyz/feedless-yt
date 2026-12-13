pub mod app;
pub(crate) mod cookies;
pub(crate) mod data;
pub(crate) mod design;
pub(crate) mod feed;
pub(crate) mod platform;
pub(crate) mod playback;

pub fn init_logging() {
    platform::logging::init();
}

#[cfg(windows)]
pub fn cookie_bridge_startup() -> Option<anyhow::Result<()>> {
    cookies::bridge::startup()
}
