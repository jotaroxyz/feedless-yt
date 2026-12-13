use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

use super::{check_cancel, ExtractionFailure, PlaybackError, ERROR_LIMIT, OUTPUT_LIMIT};
use crate::data::preferences::CookieSource;

/// Why a bounded subprocess failed. Identity only: callers choose the text.
#[derive(Debug)]
pub(crate) enum CommandError {
    /// the caller's worker was cancelled
    Cancelled,
    /// the process could not be started
    Start,
    /// the child's stdout pipe was unavailable
    OutputPipe,
    /// the child's stderr pipe was unavailable
    ErrorPipe,
    /// the stdout reader thread could not be started
    OutputReader,
    /// the stderr reader thread could not be started
    ErrorReader,
    /// the child wrote more than the caller's limit
    OutputLimit,
    /// the child outlived the caller's deadline
    Timeout,
    /// the exit status could not be read
    Wait,
    /// a reader thread's bounded output was unreadable
    UnreadableOutput,
    /// a reader thread's bounded errors were unreadable
    UnreadableErrors,
    /// a Windows system tool was not found
    SystemTools,
    /// the process exited unsuccessfully
    Exited,
}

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
        return Err(PlaybackError::Extraction(extraction_failure(
            &output.stderr,
            *source != CookieSource::None,
        )));
    }
    check_cancel(cancel)?;
    serde_json::from_slice(&output.stdout).map_err(|_| PlaybackError::ExtractionMetadata)
}

pub(super) fn browser_cookie_args(source: &CookieSource) -> &'static [&'static str] {
    match source {
        CookieSource::Chrome => &["--cookies-from-browser", "chrome"],
        CookieSource::Edge => &["--cookies-from-browser", "edge"],
        CookieSource::Brave => &["--cookies-from-browser", "brave"],
        CookieSource::Firefox => &["--cookies-from-browser", "firefox"],
        _ => &[],
    }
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
    // resolve PATH explicitly: Windows' executable search also includes the working directory.
    for directory in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        if directory.is_absolute() {
            let path = directory.join(executable);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    Err(PlaybackError::ExtractionHelperMissing)
}

pub(super) struct Output {
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    pub(super) success: bool,
}

pub(super) fn drain<R: Read>(
    mut pipe: R,
    limit: usize,
    overflow: Arc<AtomicBool>,
) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let count = pipe.read(&mut buffer)?;
        if count == 0 {
            return Ok(output);
        }
        if count > limit.saturating_sub(output.len()) {
            overflow.store(true, Ordering::Release);
            return Err(io::Error::other("process output limit exceeded"));
        }
        output.extend_from_slice(&buffer[..count]);
    }
}

pub(super) fn capture(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Duration,
    stdout_limit: usize,
    stderr_limit: usize,
) -> Result<Output, CommandError> {
    check_cancel(cancel).map_err(|_| CommandError::Cancelled)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for extraction and system helpers.
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process =
        crate::platform::process::OwnedChild::spawn(command).map_err(|_| CommandError::Start)?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or(CommandError::OutputPipe)?;
    let stderr = process.child.stderr.take().ok_or(CommandError::ErrorPipe)?;
    let overflow = Arc::new(AtomicBool::new(false));
    let flag = overflow.clone();
    let out = thread::Builder::new()
        .name("playback-stdout".into())
        .spawn(move || drain(stdout, stdout_limit, flag));
    let out = match out {
        Ok(handle) => handle,
        Err(_) => {
            let _ = process.terminate();
            return Err(CommandError::OutputReader);
        }
    };
    let flag = overflow.clone();
    let err = thread::Builder::new()
        .name("playback-stderr".into())
        .spawn(move || drain(stderr, stderr_limit, flag));
    let err = match err {
        Ok(handle) => handle,
        Err(_) => {
            let _ = process.terminate();
            let _ = out.join();
            return Err(CommandError::ErrorReader);
        }
    };
    let deadline = Instant::now() + timeout;
    let result = loop {
        if cancel.load(Ordering::Acquire) {
            break Err(CommandError::Cancelled);
        }
        if overflow.load(Ordering::Acquire) {
            break Err(CommandError::OutputLimit);
        }
        if Instant::now() >= deadline {
            break Err(CommandError::Timeout);
        }
        match process.child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => break Err(CommandError::Wait),
        }
    };
    // descendants can retain pipe handles even after the main process exits.
    let _ = process.terminate();
    let stdout = out.join();
    let stderr = err.join();
    let success = result?;
    let stdout = stdout
        .ok()
        .and_then(|r| r.ok())
        .ok_or(CommandError::UnreadableOutput)?;
    let stderr = stderr
        .ok()
        .and_then(|r| r.ok())
        .ok_or(CommandError::UnreadableErrors)?;
    check_cancel(cancel).map_err(|_| CommandError::Cancelled)?;
    Ok(Output {
        stdout,
        stderr,
        success,
    })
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

#[cfg(windows)]
pub(crate) fn system_command(name: &str) -> Result<Command, CommandError> {
    let root = std::env::var_os("SystemRoot").ok_or(CommandError::SystemTools)?;
    let path = PathBuf::from(root).join("System32").join(name);
    Ok(Command::new(path))
}

#[cfg(windows)]
pub(crate) fn run_system_command(
    command: &mut Command,
    cancel: &AtomicBool,
) -> Result<(), CommandError> {
    let output = capture(command, cancel, Duration::from_secs(5), 8192, 8192)?;
    if !output.success {
        return Err(CommandError::Exited);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn run_system_command_captured(
    command: &mut Command,
    cancel: &AtomicBool,
) -> Result<String, CommandError> {
    let output = capture(command, cancel, Duration::from_secs(5), 8192, 8192)?;
    if !output.success {
        return Err(CommandError::Exited);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The Windows default HTTPS browser as a named cookie source.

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
