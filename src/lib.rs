pub mod app;
pub(crate) mod cookies;
pub(crate) mod data;
pub(crate) mod design;
pub(crate) mod feed;
pub(crate) mod platform;
pub(crate) mod playback;

/// Initialize session logging for a GUI start.
pub fn init_logging() {
    platform::logging::init();
}

/// Native cookie-host/installer startup dispatch; `None` means the
/// arguments do not select a native-host run and the GUI should start.
#[cfg(windows)]
pub fn cookie_bridge_startup() -> Option<anyhow::Result<()>> {
    cookies::bridge::startup()
}
