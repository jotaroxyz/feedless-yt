use std::{
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Result};
use reqwest::{
    cookie::Jar,
    header::{HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
    Client,
};
use serde::{Deserialize, Serialize};
use tiny_http::{HTTPVersion, Header, Response, StatusCode};
use url::Url;

use crate::{
    logging,
    private::{protect_directory, random_token},
};

const OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
const ERROR_LIMIT: usize = 64 * 1024;
const COOKIE_LIMIT: usize = 4 * 1024 * 1024;
const HEADER_LIMIT: usize = 16 * 1024;
const WORKERS: usize = 4;
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);
const FORBIDDEN_RETRY_DELAY: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
pub(crate) enum CookieSource {
    #[default]
    DefaultBrowser,
    ConnectedBrowser,
    Chrome,
    Edge,
    Firefox,
    Brave,
    File(PathBuf),
    None,
}

#[cfg(windows)]
impl CookieSource {
    pub(crate) fn uses_connector(&self) -> bool {
        matches!(self, Self::ConnectedBrowser)
    }

    pub(crate) fn supports_connector_setup(&self) -> bool {
        self.uses_connector()
            || matches!(
                self,
                Self::DefaultBrowser | Self::Chrome | Self::Edge | Self::Brave
            )
    }
}

pub(crate) struct Media {
    pub page_url: String,
    pub subscriber_count: Option<u64>,
    pub remembered_session: bool,
    server: Server,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.server.shutdown();
    }
}

pub(crate) struct PlaybackOptions {
    pub(crate) volume_percent: u8,
    pub(crate) monitor: Option<(u32, u32)>,
}

pub(crate) fn resolve(
    id: &str,
    source: &CookieSource,
    remember_connected_cookies: bool,
    start_seconds: u64,
    background: (u8, u8, u8),
    options: PlaybackOptions,
    cancel: Arc<AtomicBool>,
) -> Result<Media> {
    crate::model::validate_video_id(id)?;
    check_cancel(&cancel)?;
    let source = match source {
        CookieSource::DefaultBrowser => default_browser(&cancel)?,
        other => other.clone(),
    };
    logging::debug(format!(
        "resolving video {id} with {}",
        cookie_source_label(&source)
    ));
    let directory = if source == CookieSource::None {
        None
    } else {
        Some(PrivateDirectory::new(&cancel)?)
    };
    let jar_path = directory.as_ref().map(|dir| dir.0.join("cookies.txt"));
    #[cfg(windows)]
    let mut fresh_connector_cookies = None;
    #[cfg(windows)]
    let mut used_cached_session = false;
    let mut remembered_session = false;
    #[cfg(not(windows))]
    let _ = remember_connected_cookies;
    if let Some(path) = &jar_path {
        let bytes = match &source {
            CookieSource::File(original) => {
                let bytes = read_cookie_file(original)?;
                parse_cookies(&bytes)?;
                bytes
            }
            #[cfg(windows)]
            source if source.uses_connector() => {
                let (bytes, used_cached) = connector_cookies(
                    &cancel,
                    remember_connected_cookies,
                    &mut fresh_connector_cookies,
                )?;
                used_cached_session = used_cached;
                remembered_session = used_cached;
                bytes
            }
            #[cfg(not(windows))]
            CookieSource::ConnectedBrowser => {
                bail!("Connected browser cookies are available on Windows; select a browser or file in Cookies settings")
            }
            _ => b"# Netscape HTTP Cookie File\n".to_vec(),
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| anyhow!("Cannot create the private playback cookie file"))?;
        file.write_all(&bytes)
            .map_err(|_| anyhow!("Cannot write the private playback cookie file"))?;
    }

    let directory_path = directory.as_ref().map(|dir| dir.0.as_path());
    logging::debug("extracting video metadata with yt-dlp");
    let mut info = extract_video_info(id, &source, jar_path.as_deref(), directory_path, &cancel);
    #[cfg(windows)]
    if info.is_err() && used_cached_session {
        // The remembered session did not pass extraction; retry once with a
        // fresh live snapshot instead of failing playback outright.
        logging::debug(
            "remembered browser session failed extraction; retrying with a live connector snapshot",
        );
        let live = live_connector_cookies(
            &cancel,
            remember_connected_cookies,
            &mut fresh_connector_cookies,
        )
        .map_err(|failure| anyhow!(failure.message()))?;
        if let Some(path) = &jar_path {
            let mut file = OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(path)
                .map_err(|_| anyhow!("Cannot write the private playback cookie file"))?;
            file.write_all(&live)
                .map_err(|_| anyhow!("Cannot write the private playback cookie file"))?;
        }
        info = extract_video_info(id, &source, jar_path.as_deref(), directory_path, &cancel);
        if info.is_ok() {
            remembered_session = false;
        }
    }
    let info = info?;
    let (videos, audio) = select_tracks(&info)?;
    logging::debug(format!(
        "selected {} video track(s) and {} audio stream(s)",
        videos.len(),
        usize::from(audio.is_some())
    ));
    #[cfg(windows)]
    if let Some(bytes) = fresh_connector_cookies {
        if remember_connected_cookies && crate::cookie_cache::store(&bytes, &cancel).is_ok() {
            logging::debug("stored the remembered browser session");
        }
    }
    let jar = Arc::new(Jar::default());
    if let Some(path) = &jar_path {
        load_cookies(&jar, &read_cookie_file(path)?)?;
    }
    drop(directory);
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .connect_timeout(UPSTREAM_TIMEOUT)
        .read_timeout(UPSTREAM_TIMEOUT)
        .cookie_provider(jar)
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !allowed_url(attempt.url()) {
                attempt.error("Playback redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| anyhow!("Cannot initialize secure playback networking"))?;
    let background = format!(
        "#{:02x}{:02x}{:02x}",
        background.0, background.1, background.2
    );
    let server = Server::new(
        client,
        videos,
        audio,
        start_seconds,
        background,
        PlaybackOptions {
            volume_percent: options.volume_percent.min(100),
            monitor: options.monitor,
        },
        cancel,
    )?;
    Ok(Media {
        page_url: format!("http://{}/{}/", server.state.host, server.state.token),
        subscriber_count: info.channel_follower_count,
        remembered_session,
        server,
    })
}

fn cookie_source_label(source: &CookieSource) -> &'static str {
    match source {
        CookieSource::DefaultBrowser => "the default browser",
        CookieSource::ConnectedBrowser => "the connected browser",
        CookieSource::Chrome => "Chrome cookies",
        CookieSource::Edge => "Edge cookies",
        CookieSource::Firefox => "Firefox cookies",
        CookieSource::Brave => "Brave cookies",
        CookieSource::File(_) => "the selected cookie file",
        CookieSource::None => "no cookies",
    }
}

#[cfg(windows)]
fn live_connector_cookies(
    cancel: &AtomicBool,
    remember_connected_cookies: bool,
    fresh_connector_cookies: &mut Option<Vec<u8>>,
) -> crate::cookie_bridge::BridgeResult<Vec<u8>> {
    let bytes = crate::cookie_bridge::snapshot_result(cancel)?;
    if remember_connected_cookies {
        *fresh_connector_cookies = Some(bytes.clone());
    }
    Ok(bytes)
}

/// Prefer a valid remembered session so routine playback does not wait on the
/// browser connector; fall back to a live snapshot, then to the cache again
/// when the connector is merely unavailable. Returns (bytes, used_cached).
#[cfg(windows)]
fn connector_cookies(
    cancel: &AtomicBool,
    remember_connected_cookies: bool,
    fresh_connector_cookies: &mut Option<Vec<u8>>,
) -> Result<(Vec<u8>, bool)> {
    if remember_connected_cookies {
        if let Some(bytes) = crate::cookie_cache::load(cancel) {
            logging::debug("using the remembered browser session for cookies");
            return Ok((bytes, true));
        }
        logging::debug("no remembered browser session; asking the connector for cookies");
    }
    match live_connector_cookies(cancel, remember_connected_cookies, fresh_connector_cookies) {
        Ok(bytes) => Ok((bytes, false)),
        Err(failure) if remember_connected_cookies && failure.cache_fallback_allowed() => {
            logging::debug(format!(
                "connector unavailable ({}); retrying with the remembered browser session",
                failure.message()
            ));
            match crate::cookie_cache::load(cancel) {
                Some(bytes) => Ok((bytes, true)),
                None => Err(anyhow!(failure.message())),
            }
        }
        Err(failure) => Err(anyhow!(failure.message())),
    }
}

fn extract_video_info(
    id: &str,
    source: &CookieSource,
    jar_path: Option<&Path>,
    directory: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<VideoInfo> {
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
        bail!(extraction_error(
            &output.stderr,
            *source != CookieSource::None
        ));
    }
    check_cancel(cancel)?;
    serde_json::from_slice(&output.stdout)
        .map_err(|_| anyhow!("yt-dlp returned invalid video metadata; update yt-dlp and retry"))
}

fn browser_cookie_args(source: &CookieSource) -> &'static [&'static str] {
    match source {
        CookieSource::Chrome => &["--cookies-from-browser", "chrome"],
        CookieSource::Edge => &["--cookies-from-browser", "edge"],
        CookieSource::Brave => &["--cookies-from-browser", "brave"],
        CookieSource::Firefox => &["--cookies-from-browser", "firefox"],
        _ => &[],
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        bail!("Playback cancelled");
    }
    Ok(())
}

fn yt_dlp_executable() -> Result<PathBuf> {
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
    bail!("Install yt-dlp beside the application or on PATH, then retry playback")
}

struct Output {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
}

fn drain<R: Read>(mut pipe: R, limit: usize, overflow: Arc<AtomicBool>) -> io::Result<Vec<u8>> {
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

fn capture(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Duration,
    stdout_limit: usize,
    stderr_limit: usize,
) -> Result<Output> {
    check_cancel(cancel)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for extraction and system helpers.
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut process = crate::process::OwnedChild::spawn(command).map_err(|_| {
        anyhow!("Cannot start playback helper; check its installation and permissions")
    })?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("Cannot read playback helper output"))?;
    let stderr = process
        .child
        .stderr
        .take()
        .ok_or_else(|| anyhow!("Cannot read playback helper errors"))?;
    let overflow = Arc::new(AtomicBool::new(false));
    let flag = overflow.clone();
    let out = thread::Builder::new()
        .name("playback-stdout".into())
        .spawn(move || drain(stdout, stdout_limit, flag));
    let out = match out {
        Ok(handle) => handle,
        Err(_) => {
            let _ = process.terminate();
            bail!("Cannot start playback output reader");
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
            bail!("Cannot start playback error reader");
        }
    };
    let deadline = Instant::now() + timeout;
    let result = loop {
        if cancel.load(Ordering::Acquire) {
            break Err(anyhow!("Playback cancelled"));
        }
        if overflow.load(Ordering::Acquire) {
            break Err(anyhow!(
                "Playback helper output exceeded the safety limit; update yt-dlp and retry"
            ));
        }
        if Instant::now() >= deadline {
            break Err(anyhow!(
                "Playback helper timed out; check the connection and Cookies setting"
            ));
        }
        match process.child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => break Err(anyhow!("Cannot wait for the playback helper")),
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
        .ok_or_else(|| anyhow!("Cannot read bounded playback helper output"))?;
    let stderr = stderr
        .ok()
        .and_then(|r| r.ok())
        .ok_or_else(|| anyhow!("Cannot read bounded playback helper errors"))?;
    check_cancel(cancel)?;
    Ok(Output {
        stdout,
        stderr,
        success,
    })
}

fn extraction_error(stderr: &[u8], cookies: bool) -> &'static str {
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
        "Cannot read the selected browser cookies; choose Connected browser and use Connect browser for Chromium browsers, or select a fresh Netscape file in Cookies settings"
    } else if text.contains("sign in")
        || text.contains("sign-in")
        || text.contains("not a bot")
        || text.contains("private video")
        || text.contains("members-only")
        || text.contains("age-restricted")
    {
        "YouTube requires an eligible signed-in account; sign in to YouTube in the connected browser profile or select its fresh Netscape file in Cookies settings"
    } else if text.contains("javascript runtime") || text.contains("js runtime") {
        "yt-dlp needs a supported JavaScript runtime; install one supported by your yt-dlp version, then retry playback"
    } else if text.contains("challenge") {
        "yt-dlp could not solve YouTube's playback challenge; update yt-dlp and its supported JavaScript runtime, then retry playback"
    } else if text.contains("not available")
        || text.contains("unavailable")
        || text.contains("removed")
    {
        "This video is unavailable to the selected account or region"
    } else if cookies {
        "Cannot resolve playback; update yt-dlp, check the connection and Cookies setting, then retry"
    } else {
        "Cannot resolve anonymous playback; update yt-dlp or select a signed-in browser in Cookies settings"
    }
}

#[cfg(windows)]
pub(crate) fn system_command(name: &str) -> Result<Command> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| anyhow!("Cannot locate Windows system tools"))?;
    let path = PathBuf::from(root).join("System32").join(name);
    Ok(Command::new(path))
}

#[cfg(windows)]
pub(crate) fn run_system_command(command: &mut Command, cancel: &AtomicBool) -> Result<()> {
    let output = capture(command, cancel, Duration::from_secs(5), 8192, 8192)?;
    if !output.success {
        bail!("Windows could not register the browser connector for the current user");
    }
    Ok(())
}

#[cfg(windows)]
fn default_browser(cancel: &AtomicBool) -> Result<CookieSource> {
    let mut command = system_command("reg.exe")?;
    command.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        "/v",
        "ProgId",
    ]);
    let output = capture(&mut command, cancel, Duration::from_secs(5), 8192, 8192)?;
    if output.success {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() == 3
                && fields[0].eq_ignore_ascii_case("ProgId")
                && fields[1] == "REG_SZ"
            {
                return browser_progid(fields[2]);
            }
        }
    }
    bail!("Cannot identify the default HTTPS browser; select a browser or file in Cookies settings")
}

#[cfg(not(windows))]
fn default_browser(_: &AtomicBool) -> Result<CookieSource> {
    bail!("Select a browser or file in Cookies settings on this platform")
}

#[cfg(any(windows, test))]
fn browser_progid(progid: &str) -> Result<CookieSource> {
    let progid = progid.to_ascii_lowercase();
    if progid == "chromehtml" || progid.starts_with("chromehtml.") {
        Ok(CookieSource::Chrome)
    } else if progid == "msedgehtm" || progid.starts_with("msedgehtm.") {
        Ok(CookieSource::Edge)
    } else if progid == "firefoxurl" || progid.starts_with("firefoxurl-") {
        Ok(CookieSource::Firefox)
    } else if progid == "bravehtml" || progid.starts_with("bravehtml.") {
        Ok(CookieSource::Brave)
    } else {
        bail!("The default HTTPS browser is unsupported; select a browser or file in Cookies settings")
    }
}

struct PrivateDirectory(PathBuf);

impl PrivateDirectory {
    fn new(cancel: &AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let base = crate::storage::ensure_app_data_dir()
            .ok_or_else(|| anyhow!("Cannot create the app data directory"))?;
        let path = base.join(format!("playback-{}", random_token()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|_| anyhow!("Cannot create a private playback directory"))?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path).map_err(|_| anyhow!("Cannot create a private playback directory"))?;
        let directory = Self(path);
        protect_directory(&directory.0, cancel)?;
        Ok(directory)
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        for _ in 0..3 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

fn read_cookie_file(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path)
        .map_err(|_| anyhow!("Cannot open the selected cookie file; check the Cookies setting"))?;
    let metadata = file
        .metadata()
        .map_err(|_| anyhow!("Cannot inspect the cookie file"))?;
    if !metadata.is_file() || metadata.len() > COOKIE_LIMIT as u64 {
        bail!("Cookies must be a regular Netscape file no larger than 4 MiB");
    }
    let mut bytes = Vec::new();
    file.take(COOKIE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!("Cannot read the cookie file"))?;
    if bytes.len() > COOKIE_LIMIT {
        bail!("Cookie file exceeded the 4 MiB limit");
    }
    Ok(bytes)
}

struct NetscapeCookie<'a> {
    domain: &'a str,
    subdomains: bool,
    path: &'a str,
    secure: bool,
    http_only: bool,
    expires: u64,
    name: &'a str,
    value: &'a str,
}

fn parse_cookies(bytes: &[u8]) -> Result<Vec<NetscapeCookie<'_>>> {
    let invalid =
        || anyhow!("Invalid Netscape cookie file; export a fresh file in Cookies settings");
    if bytes.len() > COOKIE_LIMIT {
        return Err(invalid());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if !text.lines().take(5).any(|line| {
        matches!(
            line.trim_end_matches('\r'),
            "# Netscape HTTP Cookie File" | "# HTTP Cookie File"
        )
    }) {
        return Err(invalid());
    }
    let mut cookies = Vec::new();
    for line in text.lines() {
        if line.len() > HEADER_LIMIT {
            return Err(invalid());
        }
        let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(line) => (line, true),
            None if line.starts_with('#') || line.is_empty() => continue,
            None => (line, false),
        };
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 7 {
            return Err(invalid());
        }
        let subdomains = match fields[1] {
            "TRUE" => true,
            "FALSE" => false,
            _ => return Err(invalid()),
        };
        let secure = match fields[3] {
            "TRUE" => true,
            "FALSE" => false,
            _ => return Err(invalid()),
        };
        let domain = fields[0].strip_prefix('.').unwrap_or(fields[0]);
        if domain.len() > 253
            || domain.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || !fields[2].starts_with('/')
            || fields[2]
                .bytes()
                .any(|b| !(0x21..=0x7e).contains(&b) || b == b';')
            || fields[5].is_empty()
            || !fields[5].bytes().all(header_token)
            || fields[6].chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let expires = fields[4].parse().map_err(|_| invalid())?;
        cookies.push(NetscapeCookie {
            domain,
            subdomains,
            path: fields[2],
            secure,
            http_only,
            expires,
            name: fields[5],
            value: fields[6],
        });
    }
    Ok(cookies)
}

fn load_cookies(jar: &Jar, bytes: &[u8]) -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for cookie in parse_cookies(bytes)? {
        let domain = cookie.domain.to_ascii_lowercase();
        if domain != "googlevideo.com" && !domain.ends_with(".googlevideo.com") {
            continue;
        }
        if cookie.expires != 0 && cookie.expires <= now {
            continue;
        }
        // validate the cookie-value grammar before adding Set-Cookie attributes; keep quotes intact.
        let unquoted = if cookie.value.starts_with('"') {
            cookie
                .value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
        } else {
            Some(cookie.value)
        };
        if !unquoted.is_some_and(|value| {
            value.bytes().all(
                |byte| matches!(byte, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e),
            )
        }) {
            bail!(
                "Invalid playback cookie value; export a fresh Netscape file in Cookies settings"
            );
        }
        let url = Url::parse(&format!(
            "{}://{}/",
            if cookie.secure { "https" } else { "http" },
            cookie.domain
        ))
        .map_err(|_| anyhow!("Invalid cookie domain in Netscape file"))?;
        let mut value = format!("{}={}; Path={}", cookie.name, cookie.value, cookie.path);
        if cookie.subdomains {
            value.push_str(&format!("; Domain={}", cookie.domain));
        }
        if cookie.secure {
            value.push_str("; Secure");
        }
        if cookie.http_only {
            value.push_str("; HttpOnly");
        }
        if cookie.expires != 0 {
            value.push_str(&format!(
                "; Max-Age={}",
                (cookie.expires - now).min(i64::MAX as u64)
            ));
        }
        jar.add_cookie_str(&value, &url);
    }
    Ok(())
}

#[derive(Deserialize)]
struct VideoInfo {
    #[serde(default)]
    formats: Vec<Format>,
    is_live: Option<bool>,
    live_status: Option<String>,
    channel_follower_count: Option<u64>,
    #[serde(default)]
    http_headers: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Format {
    url: Option<String>,
    protocol: Option<String>,
    manifest_url: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    ext: Option<String>,
    height: Option<f64>,
    width: Option<f64>,
    fps: Option<f64>,
    tbr: Option<f64>,
    abr: Option<f64>,
    has_drm: Option<bool>,
    #[serde(default)]
    http_headers: std::collections::BTreeMap<String, String>,
}

#[derive(Clone)]
struct Stream {
    url: Url,
    headers: HeaderMap,
}

struct VideoTrack {
    stream: Stream,
    label: String,
    width: u32,
    height: u32,
}

/// Highest track at or below the monitor's native short side (tracks are
/// best-first, so the first fit wins); if every track exceeds it, the lowest
/// track. Unknown dimensions and unknown monitors fall back to the best track.
fn default_quality_index(tracks: &[VideoTrack], monitor: Option<(u32, u32)>) -> usize {
    let Some((width, height)) = monitor.filter(|&(width, height)| width > 0 && height > 0) else {
        return 0;
    };
    let native = width.min(height);
    let short_side = |track: &VideoTrack| {
        if track.width > 0 && track.height > 0 {
            track.width.min(track.height)
        } else {
            track.height
        }
    };
    let mut lowest_known = None;
    for (index, track) in tracks.iter().enumerate() {
        let short_side = short_side(track);
        if short_side == 0 {
            continue;
        }
        lowest_known = Some(index);
        if short_side <= native {
            return index;
        }
    }
    lowest_known.unwrap_or(0)
}

fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url.fragment().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "googlevideo.com" || host.ends_with(".googlevideo.com"))
}

fn direct(format: &Format) -> bool {
    format.has_drm != Some(true)
        && format.manifest_url.is_none()
        && format
            .protocol
            .as_deref()
            .is_none_or(|protocol| protocol == "https")
        && format
            .url
            .as_deref()
            .and_then(|url| Url::parse(url).ok())
            .is_some_and(|url| {
                let path = url.path().to_ascii_lowercase();
                allowed_url(&url)
                    && !path.contains("/manifest/")
                    && !path.ends_with(".m3u8")
                    && !path.ends_with(".mpd")
            })
}

fn video_codec(format: &Format) -> bool {
    let codec = format.vcodec.as_deref().unwrap_or("");
    let vp9 = codec == "vp9" || codec.starts_with("vp9.") || codec.starts_with("vp09.");
    let avc = codec == "h264" || codec.starts_with("avc1.");
    match format.ext.as_deref() {
        Some("mp4") => vp9 || avc,
        Some("webm") => vp9,
        _ => false,
    }
}

fn audio_codec(format: &Format) -> bool {
    match format.acodec.as_deref() {
        Some("opus") => matches!(format.ext.as_deref(), Some("mp4" | "webm" | "opus" | "ogg")),
        Some("aac" | "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.29") => {
            matches!(format.ext.as_deref(), Some("mp4" | "m4a"))
        }
        _ => false,
    }
}

fn absent(codec: &Option<String>) -> bool {
    codec.as_deref().is_none_or(|codec| codec == "none")
}

fn rank_number(number: Option<f64>) -> u64 {
    number
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| (n * 1000.0) as u64)
        .unwrap_or(0)
}

fn track_rank(format: &Format) -> (u64, u64, u64, u8, u64) {
    (
        rank_number(format.height),
        rank_number(format.width),
        rank_number(format.fps),
        codec_preference(format),
        rank_number(format.tbr),
    )
}

fn quality_label(format: &Format) -> String {
    let Some(height) = format
        .height
        .filter(|height| height.is_finite() && *height > 0.0)
    else {
        return "Unknown".to_owned();
    };
    let label = format!("{}p", height.round() as u64);
    let fps = format
        .fps
        .filter(|fps| fps.is_finite() && *fps > 30.0)
        .map(|fps| fps.round() as u64);
    match fps {
        Some(fps) => format!("{label}{fps}"),
        None => label,
    }
}

fn codec_preference(format: &Format) -> u8 {
    let codec = format.vcodec.as_deref().unwrap_or("");
    if codec == "h264" || codec.starts_with("avc1.") {
        2
    } else {
        1
    }
}

fn rounded(number: Option<f64>) -> u64 {
    number
        .filter(|number| number.is_finite() && *number > 0.0)
        .map(|number| number.round() as u64)
        .unwrap_or(0)
}

/// Every supported format at a distinct resolution/fps, best first. Duplicate
/// codecs for one size collapse to the preferred codec so the menu stays short.
fn build_tracks(formats: Vec<&Format>, info: &VideoInfo) -> Result<Vec<VideoTrack>> {
    let mut candidates = formats;
    candidates.sort_by_key(|format| track_rank(format));
    candidates.reverse();
    let mut seen = Vec::new();
    let mut tracks = Vec::new();
    for format in candidates {
        // fps up to 30 shares one label, so it shares one track.
        let fps = rounded(format.fps);
        let key = (rounded(format.height), if fps > 30 { fps } else { 0 });
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        tracks.push(VideoTrack {
            stream: make_stream(format, info)?,
            label: quality_label(format),
            width: rounded(format.width).min(u64::from(u32::MAX)) as u32,
            height: rounded(format.height).min(u64::from(u32::MAX)) as u32,
        });
    }
    Ok(tracks)
}

fn select_tracks(info: &VideoInfo) -> Result<(Vec<VideoTrack>, Option<Stream>)> {
    if info.is_live == Some(true)
        || matches!(
            info.live_status.as_deref(),
            Some("is_live" | "is_upcoming" | "post_live")
        )
    {
        bail!("Live and upcoming streams are not supported by direct playback");
    }
    let audio = info
        .formats
        .iter()
        .filter(|format| direct(format) && absent(&format.vcodec) && audio_codec(format))
        .max_by_key(|format| [rank_number(format.abr), rank_number(format.tbr)]);
    if let Some(audio) = audio {
        let separate: Vec<&Format> = info
            .formats
            .iter()
            .filter(|format| direct(format) && video_codec(format) && absent(&format.acodec))
            .collect();
        if !separate.is_empty() {
            return Ok((
                build_tracks(separate, info)?,
                Some(make_stream(audio, info)?),
            ));
        }
    }
    let combined: Vec<&Format> = info
        .formats
        .iter()
        .filter(|format| direct(format) && video_codec(format) && audio_codec(format))
        .collect();
    if !combined.is_empty() {
        return Ok((build_tracks(combined, info)?, None));
    }
    bail!("No supported direct VP9/AVC video with AAC/Opus audio is available; update yt-dlp or try another video")
}

#[cfg(test)]
fn select_streams(info: &VideoInfo) -> Result<(Stream, Option<Stream>)> {
    let (mut videos, audio) = select_tracks(info)?;
    Ok((videos.remove(0).stream, audio))
}

fn make_stream(format: &Format, info: &VideoInfo) -> Result<Stream> {
    let url = format
        .url
        .as_deref()
        .and_then(|url| Url::parse(url).ok())
        .filter(allowed_url)
        .ok_or_else(|| anyhow!("Unsupported playback URL"))?;
    let mut headers = HeaderMap::new();
    for (name, value) in info.http_headers.iter().chain(format.http_headers.iter()) {
        let lower = name.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "user-agent" | "referer" | "origin" | "accept" | "accept-language"
        ) {
            continue;
        }
        if value.len() > 2048 || !value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            continue;
        }
        if matches!(lower.as_str(), "referer" | "origin") {
            let valid = Url::parse(value).ok().is_some_and(|url| {
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port_or_known_default() == Some(443)
                    && matches!(
                        url.host_str(),
                        Some("www.youtube.com" | "youtube.com" | "music.youtube.com")
                    )
                    && url.query().is_none()
                    && url.fragment().is_none()
            });
            if !valid {
                continue;
            }
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            headers.insert(name, value);
        }
    }
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    Ok(Stream { url, headers })
}

struct State {
    listener: TcpListener,
    host: String,
    token: String,
    client: Client,
    runtime: tokio::runtime::Runtime,
    videos: Vec<VideoTrack>,
    audio: Option<Stream>,
    start_seconds: u64,
    background: String,
    volume_percent: u8,
    default_quality: usize,
    stop: AtomicBool,
    cancel: Arc<AtomicBool>,
    sockets: Mutex<Vec<Option<TcpStream>>>,
}

impl State {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire)
    }

    fn close_sockets(&self) {
        if let Ok(sockets) = self.sockets.lock() {
            for socket in sockets.iter().flatten() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

struct Server {
    state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    fn new(
        client: Client,
        videos: Vec<VideoTrack>,
        audio: Option<Stream>,
        start_seconds: u64,
        background: String,
        options: PlaybackOptions,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self> {
        check_cancel(&cancel)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| anyhow!("Cannot initialize playback networking runtime"))?;
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|_| anyhow!("Cannot bind the local playback server"))?;
        listener
            .set_nonblocking(true)
            .map_err(|_| anyhow!("Cannot configure the local playback server"))?;
        let host = listener
            .local_addr()
            .map_err(|_| anyhow!("Cannot read the local playback address"))?
            .to_string();
        let default_quality = default_quality_index(&videos, options.monitor);
        let state = Arc::new(State {
            listener,
            host,
            token: random_token(),
            client,
            runtime,
            videos,
            audio,
            start_seconds,
            background,
            volume_percent: options.volume_percent,
            default_quality,
            stop: AtomicBool::new(false),
            cancel,
            sockets: Mutex::new((0..WORKERS).map(|_| None).collect()),
        });
        let mut server = Self {
            state,
            threads: Vec::new(),
        };
        for index in 0..WORKERS {
            let state = server.state.clone();
            server.threads.push(
                thread::Builder::new()
                    .name(format!("playback-http-{index}"))
                    .spawn(move || worker(state, index))
                    .map_err(|_| anyhow!("Cannot start a playback server worker"))?,
            );
        }
        let state = server.state.clone();
        server.threads.push(
            thread::Builder::new()
                .name("playback-cancel".into())
                .spawn(move || {
                    while !state.stopped() {
                        thread::sleep(Duration::from_millis(20));
                    }
                    state.close_sockets();
                })
                .map_err(|_| anyhow!("Cannot start playback cancellation monitoring"))?,
        );
        Ok(server)
    }

    fn shutdown(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        self.state.close_sockets();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker(state: Arc<State>, index: usize) {
    // reqwest/hyper responses spawn connection cleanup (notably HTTP/2 stream
    // resets) when dropped. Keep this thread inside the runtime context so
    // those drops find a reactor instead of panicking.
    let _runtime_guard = state.runtime.enter();
    while !state.stopped() {
        match state.listener.accept() {
            Ok((mut socket, address)) => {
                if !address.ip().is_loopback() {
                    continue;
                }
                if socket
                    .set_read_timeout(Some(Duration::from_millis(200)))
                    .is_err()
                    || socket
                        .set_write_timeout(Some(Duration::from_secs(1)))
                        .is_err()
                {
                    continue;
                }
                let Ok(clone) = socket.try_clone() else {
                    continue;
                };
                if let Ok(mut sockets) = state.sockets.lock() {
                    sockets[index] = Some(clone);
                } else {
                    return;
                }
                if !state.stopped() {
                    serve(&mut socket, &state);
                }
                let _ = socket.shutdown(Shutdown::Both);
                if let Ok(mut sockets) = state.sockets.lock() {
                    sockets[index] = None;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(_) => break,
        }
    }
}

struct Request {
    path: String,
    head: bool,
    range: Option<String>,
}

fn header_token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

fn read_request(socket: &mut TcpStream, state: &State) -> std::result::Result<Request, u16> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut bytes = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        if state.stopped() || Instant::now() >= deadline {
            return Err(408);
        }
        match socket.read(&mut buffer) {
            Ok(0) => return Err(400),
            Ok(count) => {
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.len() > HEADER_LIMIT {
                    return Err(431);
                }
                if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                    if end + 4 != bytes.len() {
                        return Err(400);
                    }
                    return parse_request(&bytes, &state.host);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(400),
        }
    }
}

fn parse_request(bytes: &[u8], host: &str) -> std::result::Result<Request, u16> {
    if bytes.len() > HEADER_LIMIT
        || !bytes.ends_with(b"\r\n\r\n")
        || !bytes
            .iter()
            .all(|b| b.is_ascii() && (*b >= b' ' || matches!(b, b'\r' | b'\n' | b'\t')))
    {
        return Err(400);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| 400u16)?;
    let mut lines = text[..text.len() - 4].split("\r\n");
    let mut request = lines.next().ok_or(400u16)?.split(' ');
    let method = request.next().ok_or(400u16)?;
    let path = request.next().ok_or(400u16)?;
    if request.next() != Some("HTTP/1.1") || request.next().is_some() {
        return Err(400);
    }
    if !matches!(method, "GET" | "HEAD") {
        return Err(405);
    }
    if !path.starts_with('/') || path.bytes().any(|b| b <= b' ' || b >= 0x7f) {
        return Err(400);
    }
    let mut found_host = false;
    let mut range = None;
    let mut length = false;
    for (index, line) in lines.enumerate() {
        if index >= 64 || line.len() > 4096 {
            return Err(431);
        }
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        if name.is_empty() || !name.bytes().all(header_token) {
            return Err(400);
        }
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| b < b' ' || b == 0x7f) {
            return Err(400);
        }
        match name.to_ascii_lowercase().as_str() {
            "host" => {
                if found_host || value != host {
                    return Err(400);
                }
                found_host = true;
            }
            "range" => {
                if range.is_some() || !valid_range(value) {
                    return Err(400);
                }
                range = Some(value.to_owned());
            }
            "content-length" => {
                if length || value != "0" {
                    return Err(400);
                }
                length = true;
            }
            "transfer-encoding" | "expect" | "upgrade" | "trailer" => return Err(400),
            _ => (),
        }
    }
    if !found_host {
        return Err(400);
    }
    Ok(Request {
        path: path.into(),
        head: method == "HEAD",
        range,
    })
}

fn decimal(value: &str) -> Option<u64> {
    if value.is_empty() || value.len() > 20 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn valid_range(value: &str) -> bool {
    let Some((start, end)) = value
        .strip_prefix("bytes=")
        .and_then(|range| range.split_once('-'))
    else {
        return false;
    };
    match (start.is_empty(), end.is_empty()) {
        (true, true) => false,
        (true, false) => decimal(end).is_some_and(|end| end > 0),
        (false, true) => decimal(start).is_some(),
        (false, false) => decimal(start)
            .zip(decimal(end))
            .is_some_and(|(start, end)| start <= end),
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("validated HTTP header")
}

fn local_reply(socket: &mut TcpStream, status: u16, mime: &str, body: &[u8], head: bool) {
    let headers = vec![
        header("Content-Type", mime), header("Cache-Control", "no-store"),
        header("X-Content-Type-Options", "nosniff"),
        header("Referrer-Policy", "no-referrer"),
        header("Content-Security-Policy", "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; media-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"),
    ];
    let response = Response::new(
        StatusCode(status),
        headers,
        Cursor::new(body),
        Some(body.len()),
        None,
    )
    .with_chunked_threshold(usize::MAX);
    let _ = response.raw_print(socket, HTTPVersion(1, 1), &[], head, None);
}

fn video_index(rest: &str) -> Option<usize> {
    if rest.is_empty() {
        return Some(0);
    }
    rest.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| rest.parse::<usize>().ok())
        .flatten()
}

fn serve(socket: &mut TcpStream, state: &State) {
    let request = match read_request(socket, state) {
        Ok(request) => request,
        Err(status) => {
            local_reply(
                socket,
                status,
                "text/plain",
                b"Invalid playback request",
                false,
            );
            return;
        }
    };
    let base = format!("/{}/", state.token);
    if request.path == base {
        local_reply(
            socket,
            200,
            "text/html; charset=utf-8",
            include_str!("player.html").as_bytes(),
            request.head,
        );
    } else if request.path == format!("{base}media.json") {
        let qualities: Vec<_> = state
            .videos
            .iter()
            .enumerate()
            .map(|(index, track)| {
                serde_json::json!({
                    "label": track.label,
                    "source": if index == 0 {
                        "video".to_owned()
                    } else {
                        format!("video{index}")
                    },
                })
            })
            .collect();
        let body = serde_json::json!({
            "audio": state.audio.is_some(),
            "startSeconds": state.start_seconds,
            "background": state.background,
            "volume": f64::from(state.volume_percent) / 100.0,
            "defaultQuality": state.default_quality,
            "qualities": qualities,
        })
        .to_string();
        local_reply(
            socket,
            200,
            "application/json",
            body.as_bytes(),
            request.head,
        );
    } else {
        let video_path = format!("{base}video");
        let stream = if request.path == format!("{base}audio") {
            state.audio.as_ref()
        } else if let Some(rest) = request.path.strip_prefix(&video_path) {
            video_index(rest).and_then(|index| state.videos.get(index).map(|track| &track.stream))
        } else {
            None
        };
        if let Some(stream) = stream {
            if proxy(socket, state, stream, &request).is_err() {
                // proxy errors after headers must close the connection, never append another response.
                let _ = socket.shutdown(Shutdown::Both);
            }
        } else {
            local_reply(
                socket,
                404,
                "text/plain",
                b"Playback route not found",
                request.head,
            );
        }
    }
}

fn upstream_request(state: &State, stream: &Stream, request: &Request) -> reqwest::RequestBuilder {
    let mut upstream = if request.head {
        state.client.head(stream.url.clone())
    } else {
        state.client.get(stream.url.clone())
    }
    .headers(stream.headers.clone());
    if let Some(range) = &request.range {
        upstream = upstream.header(reqwest::header::RANGE, range);
    }
    upstream
}

fn send_upstream(
    state: &State,
    stream: &Stream,
    request: &Request,
) -> std::result::Result<reqwest::Response, reqwest::Error> {
    state
        .runtime
        .block_on(upstream_request(state, stream, request).send())
}

/// Retry a 403 once immediately, then once more after a cooldown. Long
/// streams draw throttling 403s from Googlevideo under concurrent range
/// requests; the immediate retry covers transient ones without startup
/// latency, and the delayed retry recovers the throttled case.
fn send_upstream_forbidden_retry(
    state: &State,
    stream: &Stream,
    request: &Request,
    response: reqwest::Response,
) -> io::Result<reqwest::Response> {
    let as_io = |error: reqwest::Error| io::Error::other(error.to_string());
    if response.status() != reqwest::StatusCode::FORBIDDEN {
        return Ok(response);
    }
    drop(response);
    let response = send_upstream(state, stream, request).map_err(as_io)?;
    if response.status() != reqwest::StatusCode::FORBIDDEN {
        return Ok(response);
    }
    drop(response);
    wait_for_forbidden_retry(state)?;
    send_upstream(state, stream, request).map_err(as_io)
}

fn wait_for_forbidden_retry(state: &State) -> io::Result<()> {
    let deadline = Instant::now() + FORBIDDEN_RETRY_DELAY;
    while Instant::now() < deadline {
        if state.stopped() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        thread::sleep(
            Duration::from_millis(50).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    if state.stopped() {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    Ok(())
}

fn proxy(
    socket: &mut TcpStream,
    state: &State,
    stream: &Stream,
    request: &Request,
) -> io::Result<()> {
    if state.stopped() {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    let response = match send_upstream(state, stream, request) {
        Ok(response) => response,
        Err(_) => {
            local_reply(
                socket,
                502,
                "text/plain",
                b"Playback upstream unavailable; retry playback",
                request.head,
            );
            return Ok(());
        }
    };
    let response = match send_upstream_forbidden_retry(state, stream, request, response) {
        Ok(response) => response,
        Err(_) => {
            local_reply(
                socket,
                502,
                "text/plain",
                b"Playback upstream unavailable; retry playback",
                request.head,
            );
            return Ok(());
        }
    };
    if !allowed_url(response.url()) || !matches!(response.status().as_u16(), 200 | 206 | 416) {
        local_reply(
            socket,
            502,
            "text/plain",
            b"Playback upstream rejected the request; retry playback",
            request.head,
        );
        return Ok(());
    }
    let status = response.status().as_u16();
    let (mut headers, length) = match upstream_headers(status, response.headers()) {
        Some(result) => result,
        None => {
            local_reply(
                socket,
                502,
                "text/plain",
                b"Unsupported playback response",
                request.head,
            );
            return Ok(());
        }
    };
    headers.push(header("Cache-Control", "no-store"));
    headers.push(header("X-Content-Type-Options", "nosniff"));
    if status == 416 {
        return Response::new(StatusCode(416), headers, io::empty(), Some(0), None).raw_print(
            socket,
            HTTPVersion(1, 1),
            &[],
            request.head,
            None,
        );
    }
    let reader = CancelReader {
        response,
        state,
        remaining: length.map(|n| n as u64),
        chunk: Cursor::new(Vec::new()),
    };
    Response::new(StatusCode(status), headers, reader, length, None)
        .with_chunked_threshold(usize::MAX)
        .raw_print(
            CancelWriter { socket, state },
            HTTPVersion(1, 1),
            &[],
            request.head,
            None,
        )
}

fn content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (span, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = span.split_once('-')?;
    let (start, end, total) = (decimal(start)?, decimal(end)?, decimal(total)?);
    (start <= end && end < total).then_some((start, end, total))
}

fn upstream_headers(status: u16, source: &HeaderMap) -> Option<(Vec<Header>, Option<usize>)> {
    for name in [
        "content-length",
        "transfer-encoding",
        "content-range",
        "content-type",
        "content-encoding",
        "accept-ranges",
        "etag",
        "last-modified",
    ] {
        if source.get_all(name).iter().count() > 1 {
            return None;
        }
    }
    if source
        .get(reqwest::header::CONTENT_ENCODING)
        .is_some_and(|value| value != "identity")
    {
        return None;
    }
    let length = match source.get(reqwest::header::CONTENT_LENGTH) {
        Some(value) => Some(usize::try_from(decimal(value.to_str().ok()?)?).ok()?),
        None => None,
    };
    let chunked = source
        .get(reqwest::header::TRANSFER_ENCODING)
        .is_some_and(|value| value == "chunked");
    if length.is_some() && source.contains_key(reqwest::header::TRANSFER_ENCODING) {
        return None;
    }
    if status != 416 && length.is_none() && !chunked {
        return None;
    }
    if status == 206 {
        let (start, end, _) =
            content_range(source.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?)?;
        if length.is_some_and(|length| length as u64 != end - start + 1) {
            return None;
        }
    } else if status == 416 {
        decimal(
            source
                .get(reqwest::header::CONTENT_RANGE)?
                .to_str()
                .ok()?
                .strip_prefix("bytes */")?,
        )?;
    } else if source.contains_key(reqwest::header::CONTENT_RANGE) {
        return None;
    }
    if status != 416 {
        let mime = source
            .get(reqwest::header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .trim();
        if !matches!(
            mime,
            "video/mp4"
                | "video/webm"
                | "audio/mp4"
                | "audio/webm"
                | "audio/ogg"
                | "application/octet-stream"
        ) {
            return None;
        }
    }
    let mut headers = Vec::new();
    for name in [
        "content-type",
        "content-range",
        "accept-ranges",
        "etag",
        "last-modified",
    ] {
        if let Some(value) = source.get(name) {
            let value = value.to_str().ok()?;
            if value.len() > 2048 || !value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
                return None;
            }
            headers.push(header(name, value));
        }
    }
    Some((headers, length))
}

struct CancelReader<'a> {
    response: reqwest::Response,
    state: &'a State,
    remaining: Option<u64>,
    chunk: Cursor<Vec<u8>>,
}

impl Read for CancelReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.state.stopped() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let limit = self.remaining.unwrap_or(u64::MAX).min(buffer.len() as u64) as usize;
        if limit == 0 {
            return Ok(0);
        }
        if self.chunk.position() as usize == self.chunk.get_ref().len() {
            loop {
                let chunk =
                    self.state
                        .runtime
                        .block_on(self.response.chunk())
                        .map_err(|error| {
                            io::Error::new(
                                if error.is_timeout() {
                                    io::ErrorKind::TimedOut
                                } else {
                                    io::ErrorKind::Other
                                },
                                "Playback upstream read failed",
                            )
                        })?;
                if self.state.stopped() {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                match chunk {
                    Some(chunk) if chunk.is_empty() => continue,
                    Some(chunk) => self.chunk = Cursor::new(chunk.to_vec()),
                    None if self.remaining.is_some_and(|remaining| remaining != 0) => {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    None => return Ok(0),
                }
                break;
            }
        }
        let count = self.chunk.read(&mut buffer[..limit])?;
        if let Some(remaining) = &mut self.remaining {
            *remaining -= count as u64;
        }
        Ok(count)
    }
}

struct CancelWriter<'a> {
    socket: &'a mut TcpStream,
    state: &'a State,
}

impl Write for CancelWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.state.stopped() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.socket.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::cookie::CookieStore;
    use serde_json::json;

    fn format(height: u32, video: &str, audio: &str, url: &str) -> serde_json::Value {
        json!({"height":height, "vcodec":video, "acodec":audio, "url":url, "ext":"webm", "protocol":"https"})
    }

    #[test]
    fn ranking_has_no_resolution_cap_and_combined_is_a_fallback() {
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080,"vp9","none","https://v.googlevideo.com/low"),
            format(4320,"vp9","none","https://v.googlevideo.com/high"),
            format(8640,"av01.0","none","https://v.googlevideo.com/av1"),
            format(0,"none","opus","https://v.googlevideo.com/audio"),
            format(720,"vp9","opus","https://v.googlevideo.com/combined")
        ]}))
        .unwrap();
        let (video, audio) = select_streams(&info).unwrap();
        assert_eq!(video.url.path(), "/high");
        assert_eq!(audio.unwrap().url.path(), "/audio");
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(1080,"vp9","none","https://v.googlevideo.com/silent"),
            format(720,"vp9","opus","https://v.googlevideo.com/combined")
        ]}))
        .unwrap();
        let (video, audio) = select_streams(&info).unwrap();
        assert_eq!(video.url.path(), "/combined");
        assert!(audio.is_none());
    }

    #[test]
    fn tracks_list_every_resolution_best_first_and_dedupe_codecs() {
        let mut avc = format(
            720,
            "avc1.4d401f",
            "none",
            "https://v.googlevideo.com/avc720",
        );
        avc["ext"] = json!("mp4");
        let mut vp9_720 = format(720, "vp9", "none", "https://v.googlevideo.com/vp9720");
        vp9_720["tbr"] = json!(9999);
        let mut fast = format(1080, "vp9", "none", "https://v.googlevideo.com/vp91080p60");
        fast["fps"] = json!(60);
        let info: VideoInfo = serde_json::from_value(json!({"formats":[
            format(360,"vp9","none","https://v.googlevideo.com/360"),
            vp9_720,
            avc,
            format(1080,"vp9","none","https://v.googlevideo.com/vp91080"),
            fast,
            format(0,"none","opus","https://v.googlevideo.com/audio")
        ]}))
        .unwrap();
        let (tracks, audio) = select_tracks(&info).unwrap();
        assert!(audio.is_some());
        let labels: Vec<_> = tracks.iter().map(|track| track.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "1080p", "720p", "360p"]);
        // duplicate 720p collapses to the preferred AVC/mp4 format, even
        // against a much higher-bitrate VP9 track.
        assert_eq!(tracks[2].stream.url.path(), "/avc720");
        let (best, _) = select_streams(&info).unwrap();
        assert_eq!(best.url.path(), "/vp91080p60");
    }

    #[test]
    fn urls_manifests_live_and_unsupported_codecs_are_rejected() {
        for url in [
            "http://v.googlevideo.com/x",
            "https://googlevideo.com.evil.test/x",
            "https://evilgooglevideo.com/x",
            "https://user@v.googlevideo.com/x",
            "https://v.googlevideo.com:444/x",
            "file:///x",
            "https://127.0.0.1/x",
        ] {
            assert!(!allowed_url(&Url::parse(url).unwrap()));
        }
        assert!(allowed_url(
            &Url::parse("https://googlevideo.com/x").unwrap()
        ));
        for extra in [
            json!({"is_live":true}),
            json!({"live_status":"is_upcoming"}),
        ] {
            let mut data =
                json!({"formats":[format(1080,"vp9","opus","https://v.googlevideo.com/x")]});
            data.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(select_streams(&serde_json::from_value(data).unwrap()).is_err());
        }
        let mut item = format(1080, "vp9.2", "mp4a.40.2", "https://v.googlevideo.com/x");
        item["ext"] = json!("mp4");
        let info: VideoInfo = serde_json::from_value(json!({"formats":[item]})).unwrap();
        assert!(select_streams(&info).is_ok());
        for path in ["api/manifest/dash", "x.m3u8", "x.mpd"] {
            let item = format(
                1080,
                "vp9",
                "opus",
                &format!("https://v.googlevideo.com/{path}"),
            );
            let info = serde_json::from_value(json!({"formats":[item]})).unwrap();
            assert!(select_streams(&info).is_err());
        }
        for (field, value) in [
            ("protocol", json!("m3u8_native")),
            ("manifest_url", json!("https://v.googlevideo.com/m")),
            ("has_drm", json!(true)),
            ("vcodec", json!("av01.0")),
            ("acodec", json!("vorbis")),
            ("acodec", json!("mp4a.40.34")),
        ] {
            let mut item = format(1080, "vp9", "opus", "https://v.googlevideo.com/x");
            item[field] = value;
            let info = serde_json::from_value(json!({"formats":[item]})).unwrap();
            assert!(select_streams(&info).is_err());
        }
    }

    #[test]
    fn cookies_obey_domain_path_secure_and_expiry() {
        let jar = Jar::default();
        load_cookies(&jar, b"# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/media\tTRUE\t0\tsecure\tsynthetic\n\
            v.googlevideo.com\tFALSE\t/\tFALSE\t0\thost\tonly\n\
            .googlevideo.com\tTRUE\t/\tFALSE\t1\texpired\tnever\n").unwrap();
        let cookies = |url: &str| {
            jar.cookies(&Url::parse(url).unwrap())
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default()
        };
        let value = cookies("https://v.googlevideo.com/media/x");
        assert!(value.contains("secure=synthetic") && value.contains("host=only"));
        assert!(!value.contains("expired"));
        assert!(!cookies("http://v.googlevideo.com/media/x").contains("secure"));
        assert!(!cookies("https://v.googlevideo.com/else").contains("secure"));
        assert!(!cookies("https://s.v.googlevideo.com/media/x").contains("host"));
        assert!(cookies("https://evilgooglevideo.com/media/x").is_empty());
        for bytes in [
            b"not a netscape file".as_slice(),
            b"# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tx\tbad\rinjection\n",
        ] {
            assert!(parse_cookies(bytes).is_err());
        }
    }

    #[test]
    fn quoted_netscape_values_survive_and_unrelated_cookies_stay_out() {
        let bytes = b"# Netscape HTTP Cookie File\n.example.com\tTRUE\t/\tTRUE\t0\tpreference\t\"dark\"\n.youtube.com\tTRUE\t/\tTRUE\t0\tsession\t\"youtube\"\n.example.com\tTRUE\t/\tTRUE\t0\tother\ta;b,c\\d\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tpreference\t\"dark\"\n";
        let parsed = parse_cookies(bytes).unwrap();
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].value, "\"dark\"");
        assert_eq!(parsed[1].value, "\"youtube\"");
        let jar = Jar::default();
        load_cookies(&jar, bytes).unwrap();
        let value = jar
            .cookies(&Url::parse("https://v.googlevideo.com/").unwrap())
            .unwrap();
        assert_eq!(value.to_str().unwrap(), "preference=\"dark\"");
        for host in ["example.com", "youtube.com"] {
            assert!(jar
                .cookies(&Url::parse(&format!("https://{host}/")).unwrap())
                .is_none());
        }
        for value in [
            "bad; Domain=example.com",
            "\"bad; Path=/\"",
            "\"unterminated",
            "bad\rvalue",
            "bad\0value",
            "bad\nvalue",
        ] {
            let bytes = format!(
                "# Netscape HTTP Cookie File\n.googlevideo.com\tTRUE\t/\tTRUE\t0\tx\t{value}\n"
            );
            assert!(
                load_cookies(&Jar::default(), bytes.as_bytes()).is_err(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn ranges_and_request_framing_are_strict() {
        for valid in ["bytes=0-", "bytes=0-0", "bytes=-20", "bytes=5-100"] {
            assert!(valid_range(valid));
        }
        for invalid in [
            "bytes=-",
            "bytes=-0",
            "bytes=10-1",
            "bytes=0-1,2-3",
            "bytes=+1-2",
            "bytes=0-18446744073709551616",
            "bytes=0-\r\nHost:x",
        ] {
            assert!(!valid_range(invalid));
        }
        let host = "127.0.0.1:2345";
        let request = parse_request(
            b"HEAD /token/video HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nRange: bytes=5-\r\n\r\n",
            host,
        )
        .unwrap();
        assert!(request.head);
        assert_eq!(request.range.as_deref(), Some("bytes=5-"));
        for bad in [
            "GET / HTTP/1.0\r\nHost: 127.0.0.1:2345\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nHost: 127.0.0.1:2345\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nTransfer-Encoding: chunked\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:2345\r\nContent-Length: 5\r\n\r\n",
        ] {
            assert!(parse_request(bad.as_bytes(), host).is_err());
        }
    }

    #[test]
    fn upstream_ranges_preserve_status_headers_and_reject_ambiguous_framing() {
        let mut headers = HeaderMap::new();
        headers.insert("content-length", HeaderValue::from_static("10"));
        headers.insert("content-range", HeaderValue::from_static("bytes 5-14/100"));
        headers.insert("content-type", HeaderValue::from_static("video/webm"));
        headers.insert("set-cookie", HeaderValue::from_static("secret=synthetic"));
        headers.append("set-cookie", HeaderValue::from_static("second=synthetic"));
        headers.insert(
            "location",
            HeaderValue::from_static("https://v.googlevideo.com/signed"),
        );
        let (safe, length) = upstream_headers(206, &headers).unwrap();
        let wire = |status, head, headers, body: &'static [u8], length| {
            let mut output = Vec::new();
            Response::new(StatusCode(status), headers, Cursor::new(body), length, None)
                .with_chunked_threshold(usize::MAX)
                .raw_print(&mut output, HTTPVersion(1, 1), &[], head, None)
                .unwrap();
            String::from_utf8(output).unwrap()
        };
        let output = wire(206, false, safe.clone(), b"0123456789", length);
        assert!(output.starts_with("HTTP/1.1 206"));
        assert!(output
            .to_ascii_lowercase()
            .contains("content-length: 10\r\n"));
        assert!(output.ends_with("0123456789"));
        let output = wire(206, true, safe.clone(), b"0123456789", length);
        assert!(output.ends_with("\r\n\r\n"));
        assert_eq!(length, Some(10));
        assert!(safe
            .iter()
            .any(|h| h.field.equiv("content-range") && h.value.as_str() == "bytes 5-14/100"));
        assert!(!safe
            .iter()
            .any(|h| h.field.equiv("set-cookie") || h.field.equiv("location")));
        assert!(upstream_headers(200, &headers).is_none());
        headers.insert("content-length", HeaderValue::from_static("11"));
        assert!(upstream_headers(206, &headers).is_none());
        headers.remove("content-length");
        assert!(upstream_headers(206, &headers).is_none());
        headers.insert("transfer-encoding", HeaderValue::from_static("chunked"));
        assert!(upstream_headers(206, &headers).is_some());
        headers.insert("content-range", HeaderValue::from_static("bytes */100"));
        let (safe, _) = upstream_headers(416, &headers).unwrap();
        let output = wire(416, false, safe, b"", Some(0));
        assert!(output.starts_with("HTTP/1.1 416"));
        assert!(output
            .to_ascii_lowercase()
            .contains("content-range: bytes */100\r\n"));
    }

    #[test]
    fn errors_are_sanitized_and_browser_mapping_is_explicit() {
        let error = extraction_error(
            b"ERROR cookie signed=https://v.googlevideo.com/?secret=synthetic",
            true,
        );
        assert!(!error.contains("synthetic") && !error.contains("https://"));
        assert_eq!(browser_progid("ChromeHTML").unwrap(), CookieSource::Chrome);
        assert_eq!(browser_progid("MSEdgeHTM").unwrap(), CookieSource::Edge);
        assert_eq!(
            browser_progid("FirefoxURL-1234").unwrap(),
            CookieSource::Firefox
        );
        assert_eq!(browser_progid("BraveHTML").unwrap(), CookieSource::Brave);
        assert!(browser_progid("OtherHTML").is_err());
        fn assert_send<T: Send>() {}
        assert_send::<Media>();
        assert_eq!(CookieSource::default(), CookieSource::DefaultBrowser);
    }

    #[test]
    fn authentication_advice_is_not_misreported_as_a_cookie_database_error() {
        let auth = extraction_error(
            b"ERROR: Sign in to confirm you're not a bot. Use --cookies-from-browser or --cookies for authentication.",
            true,
        );
        assert!(auth.contains("eligible signed-in account"));
        for message in [
            "Could not copy Chrome cookie database",
            "sqlite3: database is locked",
            "Failed to decrypt with DPAPI",
            "Permission denied: browser/Cookies",
            "Could not find Firefox cookies database in selected profile",
        ] {
            let error = extraction_error(message.as_bytes(), true);
            assert!(error.starts_with("Cannot read the selected browser cookies"));
            assert!(error.contains("choose Connected browser"));
        }
        assert!(extraction_error(b"ERROR: cookie advice only", true)
            .starts_with("Cannot resolve playback"));
        assert!(
            extraction_error(b"No supported JavaScript runtime could be found", true)
                .contains("supported JavaScript runtime")
        );
        assert!(
            extraction_error(b"n challenge solving failed", true).contains("playback challenge")
        );
    }

    #[test]
    fn named_and_default_browsers_keep_their_cookie_sources() {
        for (progid, source, browser) in [
            ("ChromeHTML", CookieSource::Chrome, "chrome"),
            ("MSEdgeHTM", CookieSource::Edge, "edge"),
            ("BraveHTML", CookieSource::Brave, "brave"),
            ("FirefoxURL-1234", CookieSource::Firefox, "firefox"),
        ] {
            let resolved_default = browser_progid(progid).unwrap();
            assert_eq!(resolved_default, source);
            for selected in [&source, &resolved_default] {
                let mut command = Command::new("synthetic-yt-dlp");
                command.args(browser_cookie_args(selected));
                assert_eq!(
                    command.get_args().collect::<Vec<_>>(),
                    ["--cookies-from-browser", browser]
                );
                #[cfg(windows)]
                assert!(!selected.uses_connector());
            }
        }
        for source in [
            CookieSource::ConnectedBrowser,
            CookieSource::File(PathBuf::new()),
            CookieSource::None,
        ] {
            assert!(browser_cookie_args(&source).is_empty());
        }
        #[cfg(windows)]
        {
            assert!(!CookieSource::default().uses_connector());
            assert!(CookieSource::ConnectedBrowser.uses_connector());
            for source in [
                CookieSource::ConnectedBrowser,
                CookieSource::DefaultBrowser,
                CookieSource::Chrome,
                CookieSource::Edge,
                CookieSource::Brave,
            ] {
                assert!(source.supports_connector_setup());
            }
            for source in [
                CookieSource::Firefox,
                CookieSource::File(PathBuf::new()),
                CookieSource::None,
            ] {
                assert!(!source.uses_connector());
                assert!(!source.supports_connector_setup());
            }
        }
    }

    #[test]
    fn default_quality_matches_native_monitor_or_next_below() {
        let track = |width, height| VideoTrack {
            stream: Stream {
                url: Url::parse("https://v.googlevideo.com/synthetic").unwrap(),
                headers: HeaderMap::new(),
            },
            label: format!("{height}p"),
            width,
            height,
        };
        let tracks = vec![
            track(3840, 2160),
            track(2560, 1440),
            track(1920, 1080),
            track(1280, 720),
        ];
        assert_eq!(
            default_quality_index(&tracks, Some((1920, 1080))),
            2,
            "exact native"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((2560, 1440))),
            1,
            "exact native 1440p"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((1366, 768))),
            3,
            "highest below native"
        );
        assert_eq!(
            default_quality_index(&tracks, Some((800, 600))),
            3,
            "all above native: lowest available"
        );
        assert_eq!(default_quality_index(&tracks, None), 0, "unknown monitor");
        assert_eq!(
            default_quality_index(&tracks, Some((0, 0))),
            0,
            "degenerate monitor"
        );
        // portrait track: short side is the width.
        let portrait = vec![track(2160, 3840), track(720, 1280)];
        assert_eq!(default_quality_index(&portrait, Some((1920, 1080))), 1);
        // unknown dimensions never win over a known fit at or below native.
        let unknown_first = vec![track(0, 0), track(1920, 1080)];
        assert_eq!(default_quality_index(&unknown_first, Some((1920, 1080))), 1);
        assert_eq!(default_quality_index(&unknown_first, None), 0);
    }

    fn test_server() -> Server {
        let stream = Stream {
            url: Url::parse("https://v.googlevideo.com/synthetic").unwrap(),
            headers: HeaderMap::new(),
        };
        Server::new(
            Client::builder().no_proxy().build().unwrap(),
            vec![VideoTrack {
                stream,
                label: "1080p".to_owned(),
                width: 1920,
                height: 1080,
            }],
            None,
            42,
            "#102030".to_owned(),
            PlaybackOptions {
                volume_percent: 100,
                monitor: None,
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
    }

    fn request(server: &Server, path: &str, method: &str) -> String {
        let mut socket = TcpStream::connect(&server.state.host).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        write!(
            socket,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n\r\n",
            server.state.host
        )
        .unwrap();
        let mut output = String::new();
        socket.read_to_string(&mut output).unwrap();
        output
    }

    #[test]
    fn server_routes_head_and_cancellation_are_bounded() {
        let server = test_server();
        let base = format!("/{}/", server.state.token);
        let response = request(&server, &format!("{base}media.json"), "GET");
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with(
            "{\"audio\":false,\"background\":\"#102030\",\"defaultQuality\":0,\"qualities\":[{\"label\":\"1080p\",\"source\":\"video\"}],\"startSeconds\":42,\"volume\":1.0}"
        ));
        let response = request(&server, &base, "HEAD");
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with("\r\n\r\n"));
        for path in [
            "/".to_owned(),
            format!("{base}audio"),
            format!("{base}video?url=https://evil.test"),
        ] {
            assert!(request(&server, &path, "GET").starts_with("HTTP/1.1 404"));
        }
        let mut sockets = Vec::new();
        for _ in 0..WORKERS {
            let mut socket = TcpStream::connect(&server.state.host).unwrap();
            socket.write_all(b"GET /").unwrap();
            sockets.push(socket);
        }
        let started = Instant::now();
        server.state.cancel.store(true, Ordering::Release);
        drop(server);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn stream_headers_only_allow_safe_request_metadata() {
        let info: VideoInfo = serde_json::from_value(json!({"http_headers":{
            "Cookie":"secret=synthetic", "Authorization":"Bearer synthetic", "Host":"evil.test",
            "Range":"bytes=1-2", "User-Agent":"synthetic-player", "Referer":"https://www.youtube.com/"
        }, "formats":[format(1080,"vp9","opus","https://v.googlevideo.com/x")]})).unwrap();
        let (stream, _) = select_streams(&info).unwrap();
        assert_eq!(stream.headers["user-agent"], "synthetic-player");
        assert_eq!(stream.headers["referer"], "https://www.youtube.com/");
        for name in ["cookie", "authorization", "host", "range"] {
            assert!(!stream.headers.contains_key(name));
        }
    }

    #[test]
    fn incremental_reads_and_copy_cancellation_do_not_buffer_or_retry_forever() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut buffer = [0; 4096];
            let _ = socket.read(&mut buffer).unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nContent-Type: video/webm\r\n\r\nfirst").unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(2));
        });
        let server = test_server();
        let response = server
            .state
            .runtime
            .block_on(async {
                server
                    .state
                    .client
                    .get(format!("http://{address}/synthetic"))
                    .send()
                    .await
            })
            .unwrap();
        let mut reader = CancelReader {
            response,
            state: &server.state,
            remaining: Some(1000000),
            chunk: Cursor::new(Vec::new()),
        };
        let mut buffer = [0; 5];
        reader.read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"first");
        server.state.cancel.store(true, Ordering::Release);
        assert_eq!(
            io::copy(&mut reader, &mut io::sink()).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        release.send(()).unwrap();
        upstream.join().unwrap();
    }

    #[test]
    fn idle_timeout_allows_long_transfers_but_rejects_stalled_reads() {
        let idle = Duration::from_millis(200);
        for stalled in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let upstream = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(socket.read(&mut request).unwrap() > 0);
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: video/webm\r\n\r\n0").unwrap();
                if stalled {
                    thread::sleep(idle * 2);
                } else {
                    for byte in b"1234567" {
                        thread::sleep(Duration::from_millis(60));
                        socket.write_all(&[*byte]).unwrap();
                    }
                }
            });
            let server = test_server();
            let client = Client::builder()
                .no_proxy()
                .connect_timeout(idle)
                .read_timeout(idle)
                .build()
                .unwrap();
            let response = server
                .state
                .runtime
                .block_on(async { client.get(format!("http://{address}/")).send().await })
                .unwrap();
            let mut reader = CancelReader {
                response,
                state: &server.state,
                remaining: Some(8),
                chunk: Cursor::new(Vec::new()),
            };
            let start = Instant::now();
            let mut body = Vec::new();
            let result = reader.read_to_end(&mut body);
            if stalled {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
                assert!(start.elapsed() < idle * 3);
                assert_eq!(body, b"0");
            } else {
                result.unwrap();
                assert_eq!(body, b"01234567");
                assert!(start.elapsed() > idle);
            }
            upstream.join().unwrap();
        }
    }

    #[test]
    #[ignore = "synthetic subprocess fixture"]
    fn process_fixture() {
        let Ok(mode) = std::env::var("FEEDLESS_STREAM_TEST_HELPER") else {
            return;
        };
        match mode.as_str() {
            "output" => {
                io::stdout().write_all(&vec![b'A'; 32768]).unwrap();
                io::stderr().write_all(&vec![b'B'; 32768]).unwrap();
            }
            "large" => io::stdout().write_all(&vec![b'A'; 262144]).unwrap(),
            "sleep" => thread::sleep(Duration::from_secs(30)),
            _ => panic!("unknown synthetic helper mode"),
        }
        std::process::exit(0);
    }

    #[test]
    fn helpers_drain_both_pipes_and_obey_limits_deadlines_and_cancellation() {
        let command = |mode: &str| {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--ignored",
                    "--exact",
                    "stream::tests::process_fixture",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("FEEDLESS_STREAM_TEST_HELPER", mode);
            command
        };
        let output = capture(
            &mut command("output"),
            &AtomicBool::new(false),
            Duration::from_secs(5),
            ERROR_LIMIT,
            ERROR_LIMIT,
        )
        .unwrap();
        assert!(output.success);
        assert!(output
            .stdout
            .windows(32768)
            .any(|bytes| bytes.iter().all(|b| *b == b'A')));
        assert_eq!(output.stderr, vec![b'B'; 32768]);
        assert!(capture(
            &mut command("large"),
            &AtomicBool::new(false),
            Duration::from_secs(5),
            1024,
            1024
        )
        .is_err());
        let start = Instant::now();
        assert!(capture(
            &mut command("sleep"),
            &AtomicBool::new(false),
            Duration::from_millis(100),
            1024,
            1024
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::Release);
        });
        let start = Instant::now();
        let error = capture(
            &mut command("sleep"),
            &cancel,
            Duration::from_secs(5),
            1024,
            1024,
        )
        .err()
        .unwrap();
        trigger.join().unwrap();
        assert!(error.to_string().contains("cancelled"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn bounded_drains_and_private_directory_cleanup() {
        let overflow = Arc::new(AtomicBool::new(false));
        assert!(drain(Cursor::new(vec![0; 50]), 49, overflow.clone()).is_err());
        assert!(overflow.load(Ordering::Acquire));
        assert_eq!(
            drain(
                Cursor::new(vec![0; 50]),
                50,
                Arc::new(AtomicBool::new(false))
            )
            .unwrap()
            .len(),
            50
        );
        let directory = PrivateDirectory::new(&AtomicBool::new(false)).unwrap();
        let path = directory.0.clone();
        fs::write(path.join("synthetic"), b"synthetic").unwrap();
        drop(directory);
        assert!(!path.exists());
    }

    #[test]
    fn proxy_drops_upstream_responses_without_killing_workers() {
        // The proxy rejects non-Googlevideo upstreams after receiving headers and
        // drops that response on a worker thread. Repeat past WORKERS so a worker
        // killed by a drop outside the Tokio runtime cannot hide behind the pool.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = thread::spawn(move || {
            for _ in 0..8 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buffer = [0; 4096];
                let _ = socket.read(&mut buffer);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nContent-Type: video/webm\r\n\r\nfirst",
                    )
                    .unwrap();
                // Hold the connection open with an unread body: dropping the
                // proxied response must actively close it.
                let mut extra = [0; 1024];
                let _ = socket.read(&mut extra);
            }
        });
        let stream = Stream {
            url: Url::parse(&format!("http://{address}/synthetic")).unwrap(),
            headers: HeaderMap::new(),
        };
        let server = Server::new(
            Client::builder().no_proxy().build().unwrap(),
            vec![VideoTrack {
                stream,
                label: "1080p".to_owned(),
                width: 1920,
                height: 1080,
            }],
            None,
            0,
            "#000000".to_owned(),
            PlaybackOptions {
                volume_percent: 100,
                monitor: None,
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let base = format!("/{}/", server.state.token);
        for _ in 0..8 {
            let response = request(&server, &format!("{base}video"), "GET");
            assert!(response.starts_with("HTTP/1.1 502"), "{response}");
        }
        let started = Instant::now();
        drop(server);
        assert!(started.elapsed() < Duration::from_secs(2));
        upstream.join().unwrap();
    }
}
