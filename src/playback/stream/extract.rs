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
        "--extractor-args",
        "youtube:player_client=default,-visionos,mweb",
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
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(executable))
        .find(|path| path.is_file())
        .ok_or(PlaybackError::Extraction(ExtractionError::HelperMissing))
}

pub(super) fn extraction_failure(stderr: &[u8], cookies: bool) -> ExtractionFailure {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if has(&[
        "could not copy chrome cookie database",
        "could not copy edge cookie database",
        "database is locked",
        "failed to access cookie",
    ]) || (has(&["failed to decrypt", "unable to decrypt"])
        && has(&["cookie", "dpapi", "keyring"]))
        || (has(&["could not find", "permission denied", "access is denied"])
            && has(&["cookie", "profile"]))
    {
        ExtractionFailure::CookieDatabase
    } else if has(&[
        "sign in",
        "sign-in",
        "not a bot",
        "private video",
        "members-only",
        "age-restricted",
    ]) {
        ExtractionFailure::SignInRequired
    } else if has(&["javascript runtime", "js runtime"]) {
        ExtractionFailure::JavaScriptRuntime
    } else if text.contains("challenge") {
        ExtractionFailure::Challenge
    } else if has(&["not available", "unavailable", "removed"]) {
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
    #[serde(default)]
    pub(super) subtitles: Option<std::collections::BTreeMap<String, Vec<SubtitleFormat>>>,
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
    pub(super) language: Option<String>,
    pub(super) language_preference: Option<i64>,
    pub(super) format_note: Option<String>,
    #[serde(default)]
    pub(super) http_headers: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(super) struct SubtitleFormat {
    pub(super) url: Option<String>,
    pub(super) ext: Option<String>,
    pub(super) name: Option<String>,
}
