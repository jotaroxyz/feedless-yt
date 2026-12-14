use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

use serde::Deserialize;

use super::{
    check_cancel, ExtractionError, ExtractionFailure, PlaybackError, ERROR_LIMIT, OUTPUT_LIMIT,
};
use crate::data::preferences::CookieSource;
use crate::platform::{browser::Browser, process::capture};

pub(super) fn extract_video_info(
    id: &str,
    source: &CookieSource,
    jar_path: Option<&Path>,
    directory: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<VideoInfo, PlaybackError> {
    let mut command = Command::new(yt_dlp_executable()?);
    command.args([
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-cache-dir",
        "--no-playlist",
        "--skip-download",
        "--dump-single-json",
        "--no-warnings",
        "--socket-timeout",
        "15",
        "--retries",
        "1",
    ]);
    if let Some(directory) = directory {
        command
            .env("TMP", directory)
            .env("TEMP", directory)
            .env("TMPDIR", directory);
    }
    if let Some(path) = jar_path {
        command.arg("--cookies").arg(path);
    }
    command.args(browser_cookie_args(source));
    command
        .arg("--")
        .arg(format!("https://www.youtube.com/watch?v={id}"));
    let output = capture(
        &mut command,
        cancel,
        Duration::from_secs(90),
        OUTPUT_LIMIT,
        ERROR_LIMIT,
    )?;
    if !output.success {
        return Err(PlaybackError::Extraction(ExtractionError::Failed(
            extraction_failure(&output.stderr, *source != CookieSource::None),
        )));
    }
    check_cancel(cancel)?;
    serde_json::from_slice(&output.stdout)
        .map_err(|_| PlaybackError::Extraction(ExtractionError::Metadata))
}

pub(super) fn browser_cookie_args(source: &CookieSource) -> &'static [&'static str] {
    Browser::from_source(source).map_or(&[], Browser::cookie_args)
}

fn yt_dlp_executable() -> Result<PathBuf, PlaybackError> {
    let executable = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|parent| parent.join(executable)));
    if let Some(path) = sibling.filter(|path| path.is_file()) {
        return Ok(path);
    }
    for directory in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        if directory.is_absolute() {
            let path = directory.join(executable);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    Err(PlaybackError::Extraction(ExtractionError::HelperMissing))
}

pub(super) fn extraction_failure(stderr: &[u8], cookies: bool) -> ExtractionFailure {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if text.contains("could not copy chrome cookie database")
        || text.contains("could not copy edge cookie database")
        || text.contains("database is locked")
        || (text.contains("failed to decrypt") || text.contains("unable to decrypt"))
            && (text.contains("cookie") || text.contains("dpapi") || text.contains("keyring"))
        || text.contains("failed to access cookie")
        || text.contains("could not find") && (text.contains("cookie") || text.contains("profile"))
        || text.contains("permission denied")
            && (text.contains("cookie") || text.contains("profile"))
        || text.contains("access is denied")
            && (text.contains("cookie") || text.contains("profile"))
    {
        ExtractionFailure::CookieDatabase
    } else if text.contains("sign in")
        || text.contains("sign-in")
        || text.contains("not a bot")
        || text.contains("private video")
        || text.contains("members-only")
        || text.contains("age-restricted")
    {
        ExtractionFailure::SignInRequired
    } else if text.contains("javascript runtime") || text.contains("js runtime") {
        ExtractionFailure::JavaScriptRuntime
    } else if text.contains("challenge") {
        ExtractionFailure::Challenge
    } else if text.contains("not available")
        || text.contains("unavailable")
        || text.contains("removed")
    {
        ExtractionFailure::Unavailable
    } else {
        ExtractionFailure::Other { cookies }
    }
}

#[derive(Deserialize)]
pub(super) struct VideoInfo {
    #[serde(default)]
    pub(super) formats: Vec<Format>,
    pub(super) is_live: Option<bool>,
    pub(super) live_status: Option<String>,
    pub(super) channel_follower_count: Option<u64>,
    #[serde(default)]
    pub(super) http_headers: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(super) struct Format {
    pub(super) url: Option<String>,
    pub(super) protocol: Option<String>,
    pub(super) manifest_url: Option<String>,
    pub(super) vcodec: Option<String>,
    pub(super) acodec: Option<String>,
    pub(super) ext: Option<String>,
    pub(super) height: Option<f64>,
    pub(super) width: Option<f64>,
    pub(super) fps: Option<f64>,
    pub(super) tbr: Option<f64>,
    pub(super) abr: Option<f64>,
    pub(super) has_drm: Option<bool>,
    #[serde(default)]
    pub(super) http_headers: std::collections::BTreeMap<String, String>,
}
