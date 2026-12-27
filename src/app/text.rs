mod cookies;
mod feed;
mod playback;
mod storage;
#[cfg(windows)]
mod update;

#[cfg(windows)]
pub(crate) use cookies::cookie_failure;
pub(crate) use feed::feed;
#[cfg(test)]
pub(crate) use playback::command;
pub(crate) use playback::playback;
pub(crate) use storage::storage;
#[cfg(windows)]
pub(crate) use update::update;

pub(crate) const INVALID_VIDEO_ID: &str = "Invalid YouTube video ID";
