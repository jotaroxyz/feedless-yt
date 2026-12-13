//! playback cookie sources: netscape files, the saved session cache, and the browser connector.

#[cfg(any(windows, test))]
pub(crate) mod bridge;
#[cfg(windows)]
pub(crate) mod cache;
pub(crate) mod netscape;
