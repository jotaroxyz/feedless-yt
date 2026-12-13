//! yt-dlp extraction, media proxy, and native HTML5 player.

#[cfg(target_os = "windows")]
pub(crate) mod player;
pub(crate) mod stream;
