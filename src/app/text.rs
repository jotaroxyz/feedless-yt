mod cookies;
mod feed;
mod playback;
mod storage;

pub(crate) use cookies::{cookie, cookie_failure};
pub(crate) use feed::feed;
#[cfg(test)]
pub(crate) use playback::command;
pub(crate) use playback::playback;
pub(crate) use storage::storage;

pub(crate) const COOKIE_SETUP_COMPLETE: &str = "Connector registered. Load the unpacked extension from the opened folder in your browser's extensions page, sign in to YouTube there if needed, then check the connection.";

pub(crate) const INVALID_VIDEO_ID: &str = "Invalid YouTube video ID";
