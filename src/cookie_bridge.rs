use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::{
    logging,
    private::{protect_directory, random_token},
};

#[cfg(windows)]
const HOST_NAME: &str = "com.feedless_yt.cookies";
#[cfg(windows)]
const ORIGIN: &str = "chrome-extension://imoohedgfdieiookldengoegnnhabmdh/";
const MESSAGE_LIMIT: usize = 512 * 1024;
const DESCRIPTOR_LIMIT: usize = 4096;
const REQUEST_LIMIT: usize = 1024;
const COOKIE_COUNT_LIMIT: usize = 1024;
const POLL: Duration = Duration::from_millis(50);
const COOKIE_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(windows)]
const SETUP_STATUS: &str = "Connector registered. Load the unpacked extension from the opened folder in your browser's extensions page, sign in to YouTube there if needed, then check the connection.";

pub(crate) type BridgeResult<T> = std::result::Result<T, Failure>;

/// Process image name for the default HTTPS browser's cookie source, or
/// `None` for unsupported browsers. Used to detect an already-running
/// browser without ever launching one.
#[cfg(any(windows, test))]
pub(crate) fn browser_image_name(source: &crate::stream::CookieSource) -> Option<&'static str> {
    match source {
        crate::stream::CookieSource::Chrome => Some("chrome.exe"),
        crate::stream::CookieSource::Edge => Some("msedge.exe"),
        crate::stream::CookieSource::Brave => Some("brave.exe"),
        crate::stream::CookieSource::Firefox => Some("firefox.exe"),
        _ => None,
    }
}

/// Whether `tasklist` output contains a process with this image name.
#[cfg(any(windows, test))]
fn tasklist_has_image(output: &str, image: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.split(',').next())
        .any(|name| name.trim_matches('"').eq_ignore_ascii_case(image))
}

/// Detect whether the user's default browser is already running. Never
/// launches anything; any failure reads as "not running".
#[cfg(windows)]
pub(crate) fn default_browser_running(cancel: &AtomicBool) -> bool {
    let Ok(source) = crate::stream::default_browser_source(cancel) else {
        return false;
    };
    let Some(image) = browser_image_name(&source) else {
        return false;
    };
    let Ok(mut command) = crate::stream::system_command("tasklist.exe") else {
        return false;
    };
    command.args(["/FO", "CSV", "/NH", "/FI", &format!("IMAGENAME eq {image}")]);
    crate::stream::run_system_command_captured(&mut command, cancel)
        .is_ok_and(|output| tasklist_has_image(&output, image))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    Cancelled,
    Disconnected,
    Timeout,
    InvalidResponse,
    CookiesUnavailable,
    SignInRequired,
}

impl Failure {
    pub(crate) fn cache_fallback_allowed(self) -> bool {
        matches!(
            self,
            Self::Disconnected | Self::Timeout | Self::CookiesUnavailable
        )
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "Playback cancelled",
            Self::Disconnected => "Browser not connected. Open the browser profile with the Feedless connector, or use Connect browser to set it up.",
            Self::Timeout => "The browser connector timed out. Open its browser profile and check the connection again.",
            Self::InvalidResponse => "The browser connector returned invalid cookies. Reload the connector in the browser, then check the connection again.",
            Self::CookiesUnavailable => "Cannot read YouTube cookies from the connected browser. Check the connector's cookies permission, then check the connection again.",
            Self::SignInRequired => "You're not signed in to YouTube in that browser profile. Sign in there, then check the connection again.",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserCookie {
    domain: String,
    path: String,
    name: String,
    value: String,
    secure: bool,
    http_only: bool,
    host_only: bool,
    session: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "expiration"
    )]
    expiration_date: Option<u64>,
}

fn expiration<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<u64>, D::Error> {
    u64::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum NativeMessage {
    Hello {
        version: u32,
    },
    Cookies {
        id: u64,
        cookies: Vec<BrowserCookie>,
    },
    Error {
        id: u64,
        code: NativeError,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum NativeError {
    CookiesUnavailable,
    InvalidResponse,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum NativeRequest {
    Cookies { id: u64 },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    version: u32,
    port: u16,
    token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Reply {
    Cookies { cookies: Vec<BrowserCookie> },
    Error { code: Failure },
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn netscape(cookies: &[BrowserCookie], now: u64) -> BridgeResult<Vec<u8>> {
    if cookies.len() > COOKIE_COUNT_LIMIT {
        return Err(Failure::InvalidResponse);
    }
    let mut output = String::from("# Netscape HTTP Cookie File\n");
    let mut signed_in = false;
    for cookie in cookies {
        let domain = cookie.domain.strip_prefix('.').unwrap_or(&cookie.domain);
        if domain.len() > 253
            || !(domain == "youtube.com" || domain.ends_with(".youtube.com"))
            || domain.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || cookie.host_only && cookie.domain.starts_with('.')
            || !cookie.path.starts_with('/')
            || cookie.path.len() > 2048
            || !cookie
                .path
                .bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && b != b';')
            || cookie.name.is_empty()
            || cookie.name.len() > 256
            || !cookie
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            || cookie.value.len() > 8192
            || cookie.value.chars().any(char::is_control)
            || cookie.session && cookie.expiration_date.is_some()
            || !cookie.session && !cookie.expiration_date.is_some_and(|expiry| expiry > 0)
        {
            return Err(Failure::InvalidResponse);
        }
        signed_in |= matches!(
            cookie.name.as_str(),
            "SAPISID" | "__Secure-3PAPISID" | "__Secure-1PAPISID"
        ) && !cookie.value.is_empty()
            && (cookie.session || cookie.expiration_date.is_some_and(|expiry| expiry > now))
            && cookie.path == "/"
            && (domain == "www.youtube.com" || domain == "youtube.com" && !cookie.host_only);
        use std::fmt::Write;
        writeln!(
            output,
            "{}{}{}\t{}\t{}\t{}\t{}\t{}\t{}",
            if cookie.http_only { "#HttpOnly_" } else { "" },
            if cookie.host_only { "" } else { "." },
            domain,
            if cookie.host_only { "FALSE" } else { "TRUE" },
            cookie.path,
            if cookie.secure { "TRUE" } else { "FALSE" },
            cookie.expiration_date.unwrap_or(0),
            cookie.name,
            cookie.value,
        )
        .map_err(|_| Failure::InvalidResponse)?;
        if output.len() > MESSAGE_LIMIT {
            return Err(Failure::InvalidResponse);
        }
    }
    if !signed_in {
        return Err(Failure::SignInRequired);
    }
    Ok(output.into_bytes())
}

fn invalid_frame() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid browser connector message",
    )
}

fn read_exact(
    reader: &mut impl Read,
    mut bytes: &mut [u8],
    check: &mut impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    while !bytes.is_empty() {
        check()?;
        match reader.read(bytes) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => bytes = &mut bytes[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn read_frame(
    reader: &mut impl Read,
    limit: usize,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    read_exact(reader, &mut header, &mut check)?;
    let length = u32::from_ne_bytes(header) as usize;
    if length == 0 || length > limit {
        return Err(invalid_frame());
    }
    let mut bytes = vec![0; length];
    read_exact(reader, &mut bytes, &mut check)?;
    Ok(bytes)
}

fn write_frame(
    writer: &mut impl Write,
    value: &impl Serialize,
    limit: usize,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| invalid_frame())?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(invalid_frame());
    }
    for mut part in [
        (bytes.len() as u32).to_ne_bytes().as_slice(),
        bytes.as_slice(),
    ] {
        while !part.is_empty() {
            check()?;
            match writer.write(part) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => part = &part[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => return Err(error),
            }
        }
    }
    check()?;
    writer.flush()
}

fn tick(cancel: &AtomicBool, deadline: Instant) -> io::Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(io::ErrorKind::Interrupted.into())
    } else if Instant::now() >= deadline {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Ok(())
    }
}

fn read_file(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(invalid_frame());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid_frame());
    }
    Ok(bytes)
}

#[cfg(windows)]
pub(crate) fn connector_directory() -> Result<PathBuf> {
    crate::storage::state_path()
        .and_then(|path| path.parent().map(|parent| parent.join("browser-connector")))
        .ok_or_else(|| anyhow!("Cannot locate the browser connector app data directory"))
}

struct Discovery {
    path: PathBuf,
    bytes: Vec<u8>,
}

impl Discovery {
    fn publish(directory: &Path, descriptor: &Descriptor, cancel: &AtomicBool) -> Result<Self> {
        fs::create_dir_all(directory)
            .map_err(|_| anyhow!("Cannot create the browser connector directory"))?;
        protect_directory(directory, cancel)?;
        let path = directory.join("connection.json");
        let temporary = directory.join(format!("connection-{}.tmp", random_token()));
        let bytes = serde_json::to_vec(descriptor)
            .map_err(|_| anyhow!(Failure::InvalidResponse.message()))?;
        let result = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            drop(file);
            fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
            bail!("Cannot publish the private browser connector connection");
        }
        Ok(Self { path, bytes })
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if read_file(&self.path, DESCRIPTOR_LIMIT).is_ok_and(|bytes| bytes == self.bytes) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(windows)]
pub(crate) fn snapshot_result(cancel: &AtomicBool) -> BridgeResult<Vec<u8>> {
    if cancel.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    let directory = connector_directory().map_err(|_| Failure::Disconnected)?;
    logging::debug("asking the browser connector for fresh cookies");
    let result = snapshot_from(&directory.join("connection.json"), cancel);
    match &result {
        Ok(_) => logging::debug("received fresh browser connector cookies"),
        Err(failure) => logging::debug(format!(
            "browser connector cookie request failed: {failure:?}"
        )),
    }
    result
}

fn snapshot_from(path: &Path, cancel: &AtomicBool) -> BridgeResult<Vec<u8>> {
    let deadline = Instant::now() + COOKIE_TIMEOUT + Duration::from_secs(5);
    tick(cancel, deadline).map_err(|_| Failure::Cancelled)?;
    let bytes = read_file(path, DESCRIPTOR_LIMIT).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            Failure::InvalidResponse
        } else {
            Failure::Disconnected
        }
    })?;
    let descriptor: Descriptor =
        serde_json::from_slice(&bytes).map_err(|_| Failure::InvalidResponse)?;
    if descriptor.version != 1
        || descriptor.port == 0
        || descriptor.token.len() != 40
        || !descriptor.token.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(Failure::InvalidResponse);
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, descriptor.port));
    logging::debug("connecting to the browser connector");
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|_| Failure::Disconnected)?;
    let response = (|| -> io::Result<Reply> {
        socket.set_read_timeout(Some(POLL))?;
        socket.set_write_timeout(Some(POLL))?;
        write_frame(
            &mut socket,
            &Request {
                token: descriptor.token,
            },
            REQUEST_LIMIT,
            || tick(cancel, deadline),
        )?;
        let bytes = read_frame(&mut socket, MESSAGE_LIMIT, || tick(cancel, deadline))?;
        serde_json::from_slice(&bytes).map_err(|_| invalid_frame())
    })();
    if cancel.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(Failure::Timeout);
    }
    match response.map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            Failure::InvalidResponse
        } else {
            Failure::Disconnected
        }
    })? {
        Reply::Cookies { cookies } => netscape(&cookies, now()),
        Reply::Error { code } => {
            logging::debug(format!(
                "the browser connector refused cookies with {code:?}"
            ));
            Err(code)
        }
    }
}

struct NativePort {
    incoming: Receiver<NativeMessage>,
    outgoing: SyncSender<(u64, SyncSender<bool>)>,
    stopped: Arc<AtomicBool>,
}

impl NativePort {
    fn new(input: impl Read + Send + 'static, output: impl Write + Send + 'static) -> Result<Self> {
        let (incoming_tx, incoming) = mpsc::sync_channel(1);
        let (outgoing, outgoing_rx) = mpsc::sync_channel::<(u64, SyncSender<bool>)>(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        thread::Builder::new()
            .name("cookie-bridge-input".into())
            .spawn(move || {
                let mut input = input;
                while let Ok(bytes) = read_frame(&mut input, MESSAGE_LIMIT, || Ok(())) {
                    let Ok(message) = serde_json::from_slice(&bytes) else {
                        break;
                    };
                    if incoming_tx.send(message).is_err() {
                        break;
                    }
                }
                flag.store(true, Ordering::Release);
            })
            .map_err(|_| anyhow!("Cannot start the browser connector input"))?;
        let flag = stopped.clone();
        thread::Builder::new()
            .name("cookie-bridge-output".into())
            .spawn(move || {
                let mut output = output;
                while let Ok((id, written)) = outgoing_rx.recv() {
                    let success = write_frame(
                        &mut output,
                        &NativeRequest::Cookies { id },
                        MESSAGE_LIMIT,
                        || Ok(()),
                    )
                    .is_ok();
                    if !success {
                        flag.store(true, Ordering::Release);
                    }
                    let _ = written.try_send(success);
                    if !success {
                        break;
                    }
                }
            })
            .map_err(|_| anyhow!("Cannot start the browser connector output"))?;
        Ok(Self {
            incoming,
            outgoing,
            stopped,
        })
    }

    fn hello(&self) -> BridgeResult<()> {
        match self.incoming.recv_timeout(Duration::from_secs(10)) {
            Ok(NativeMessage::Hello { version: 1 }) => Ok(()),
            _ => Err(Failure::InvalidResponse),
        }
    }

    fn cookies(
        &self,
        id: u64,
        socket: &TcpStream,
        deadline: Instant,
    ) -> BridgeResult<Vec<BrowserCookie>> {
        let (written_tx, written) = mpsc::sync_channel(1);
        let mut request = (id, written_tx);
        loop {
            self.check(socket, deadline)?;
            match self.outgoing.try_send(request) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Full(pending)) => {
                    request = pending;
                    thread::sleep(POLL);
                }
                Err(mpsc::TrySendError::Disconnected(_)) => return Err(Failure::Disconnected),
            }
        }
        loop {
            self.check(socket, deadline)?;
            match written.recv_timeout(POLL) {
                Ok(true) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => return Err(Failure::Disconnected),
            }
        }
        loop {
            self.check(socket, deadline)?;
            match self.incoming.recv_timeout(POLL) {
                Ok(NativeMessage::Cookies {
                    id: reply_id,
                    cookies,
                }) if reply_id == id => {
                    netscape(&cookies, now())?;
                    return Ok(cookies);
                }
                Ok(NativeMessage::Error { id: reply_id, code }) if reply_id == id => {
                    return Err(match code {
                        NativeError::CookiesUnavailable => Failure::CookiesUnavailable,
                        NativeError::InvalidResponse => Failure::InvalidResponse,
                    });
                }
                Ok(NativeMessage::Hello { .. }) => return Err(Failure::InvalidResponse),
                Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Failure::Disconnected),
            }
        }
    }

    fn check(&self, socket: &TcpStream, deadline: Instant) -> BridgeResult<()> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(Failure::Disconnected);
        }
        if Instant::now() >= deadline {
            return Err(Failure::Timeout);
        }
        match socket.peek(&mut [0]) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
            _ => Err(Failure::Disconnected),
        }
    }
}

impl Drop for NativePort {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

fn serve(listener: TcpListener, port: &NativePort, token: &str) -> Result<()> {
    listener.set_nonblocking(true)?;
    let mut id = 0_u64;
    while !port.stopped.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut socket, _)) => {
                let deadline = Instant::now() + Duration::from_secs(2);
                socket.set_read_timeout(Some(POLL))?;
                socket.set_write_timeout(Some(POLL))?;
                let request =
                    read_frame(&mut socket, REQUEST_LIMIT, || tick(&port.stopped, deadline))
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Request>(&bytes).ok());
                if !request.is_some_and(|request| request.token == token) {
                    continue;
                }
                socket.set_nonblocking(true)?;
                id = id
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("Browser connector request limit reached"))?;
                let reply = match port.cookies(id, &socket, Instant::now() + COOKIE_TIMEOUT) {
                    Ok(cookies) => Reply::Cookies { cookies },
                    Err(code) => Reply::Error { code },
                };
                let deadline = Instant::now() + Duration::from_secs(2);
                let _ = write_frame(&mut socket, &reply, MESSAGE_LIMIT, || {
                    tick(&port.stopped, deadline)
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                // replies from cancelled or timed-out requests cannot satisfy another request.
                for _ in 0..4 {
                    match port.incoming.try_recv() {
                        Ok(NativeMessage::Hello { .. }) => {
                            bail!("Invalid browser connector handshake")
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => bail!("The browser connector listener stopped"),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn single_host(directory: &Path) -> Result<std::os::windows::io::OwnedHandle> {
    use sha2::{Digest, Sha256};
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    let hash = Sha256::digest(directory.as_os_str().as_encoded_bytes());
    let name: Vec<_> = format!("Local\\FeedlessYtCookies-{hash:x}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let raw = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if raw.is_null() {
        bail!("Cannot reserve the browser connector for this user");
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if exists {
        bail!("Another browser profile is already connected; disable its Feedless connector before connecting this profile");
    }
    Ok(handle)
}

#[cfg(windows)]
fn run_host() -> Result<()> {
    let port = NativePort::new(io::stdin(), io::stdout())?;
    port.hello().map_err(|failure| anyhow!(failure.message()))?;
    let directory = connector_directory()?;
    let _single_host = single_host(&directory)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| anyhow!("Cannot start the private browser connector listener"))?;
    let descriptor = Descriptor {
        version: 1,
        port: listener.local_addr()?.port(),
        token: random_token(),
    };
    let _discovery = Discovery::publish(&directory, &descriptor, &port.stopped)?;
    serve(listener, &port, &descriptor.token)
}

#[cfg(windows)]
pub(crate) fn startup() -> Option<Result<()>> {
    let argument = std::env::args_os().nth(1)?;
    if argument == "--install-cookie-bridge" {
        return Some(install(&AtomicBool::new(false)).map(|_| ()));
    }
    if argument
        .to_string_lossy()
        .starts_with("chrome-extension://")
    {
        return Some(if argument == ORIGIN {
            run_host()
        } else {
            Err(anyhow!("Unsupported browser connector origin"))
        });
    }
    None
}

#[cfg(windows)]
struct Installation {
    manifest: PathBuf,
}

#[cfg(windows)]
fn install(cancel: &AtomicBool) -> Result<Installation> {
    let directory = connector_directory()?;
    fs::create_dir_all(&directory)
        .map_err(|_| anyhow!("Cannot create the browser connector directory"))?;
    protect_directory(&directory, cancel)?;
    let extension = directory.join("extension");
    fs::create_dir_all(&extension)
        .map_err(|_| anyhow!("Cannot create the browser connector extension folder"))?;
    for (path, contents) in [
        (
            extension.join("manifest.json"),
            include_str!("../browser-connector/manifest.json"),
        ),
        (
            extension.join("worker.js"),
            include_str!("../browser-connector/worker.js"),
        ),
        (
            directory.join("README.md"),
            include_str!("../browser-connector/README.md"),
        ),
    ] {
        tick(cancel, Instant::now() + Duration::from_secs(5))
            .map_err(|_| anyhow!("Browser connector setup cancelled"))?;
        fs::write(path, contents)
            .map_err(|_| anyhow!("Cannot install the bundled browser connector files"))?;
    }
    let host_manifest = directory.join("host.json");
    let executable = std::env::current_exe()
        .map_err(|_| anyhow!("Cannot locate the application for browser connector setup"))?;
    fs::write(
        &host_manifest,
        serde_json::to_vec_pretty(&serde_json::json!({
            "name": HOST_NAME,
            "description": "Feedless YouTube cookies",
            "path": executable,
            "type": "stdio",
            "allowed_origins": [ORIGIN],
        }))?,
    )
    .map_err(|_| anyhow!("Cannot write the browser connector host manifest"))?;
    for browser in [
        r"HKCU\Software\Microsoft\Edge",
        r"HKCU\Software\Google\Chrome",
    ] {
        let mut command = crate::stream::system_command("reg.exe")?;
        command
            .args([
                "add",
                &format!(r"{browser}\NativeMessagingHosts\{HOST_NAME}"),
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
            ])
            .arg(&host_manifest)
            .arg("/f");
        crate::stream::run_system_command(&mut command, cancel)?;
    }
    Ok(Installation {
        manifest: extension.join("manifest.json"),
    })
}

#[cfg(windows)]
pub(crate) fn install_and_open(cancel: &AtomicBool) -> Result<String> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let installation = install(cancel)?;
    // shell applications outlive setup; Windows needs no child reaper.
    #[allow(clippy::zombie_processes)]
    let launch = |command: &mut Command| -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            bail!("Browser connector setup cancelled");
        }
        command.creation_flags(0x0800_0000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|_| anyhow!("Browser connector installed; open the extension folder in the app data browser-connector directory"))?;
        Ok(())
    };
    let root =
        std::env::var_os("SystemRoot").ok_or_else(|| anyhow!("Cannot locate Windows Explorer"))?;
    launch(
        Command::new(PathBuf::from(root).join("explorer.exe"))
            .arg(format!("/select,{}", installation.manifest.display())),
    )?;
    let mut extensions = crate::stream::system_command("rundll32.exe")?;
    let _ = launch(extensions.args([
        "url.dll,FileProtocolHandler",
        "microsoft-edge:edge://extensions",
    ]));
    Ok(SETUP_STATUS.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{io::Cursor, net::Shutdown, thread::JoinHandle};

    fn cookie() -> BrowserCookie {
        BrowserCookie {
            domain: ".youtube.com".into(),
            path: "/".into(),
            name: "SAPISID".into(),
            value: "synthetic".into(),
            secure: true,
            http_only: true,
            host_only: false,
            session: true,
            expiration_date: None,
        }
    }

    fn temporary_directory() -> PathBuf {
        std::env::temp_dir().join(format!("feedless-connector-test-{}", random_token()))
    }

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    fn send(socket: &mut TcpStream, message: &impl Serialize) {
        let deadline = Instant::now() + Duration::from_secs(3);
        socket.set_write_timeout(Some(POLL)).unwrap();
        write_frame(socket, message, MESSAGE_LIMIT, || {
            tick(&AtomicBool::new(false), deadline)
        })
        .unwrap();
    }

    fn receive(socket: &mut TcpStream) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(3);
        socket.set_read_timeout(Some(POLL)).unwrap();
        let bytes = read_frame(socket, MESSAGE_LIMIT, || {
            tick(&AtomicBool::new(false), deadline)
        })
        .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    struct Fixture {
        extension: TcpStream,
        directory: PathBuf,
        address: SocketAddr,
        stopped: Arc<AtomicBool>,
        server: Option<JoinHandle<Result<()>>>,
    }

    impl Fixture {
        fn new() -> Self {
            let (mut extension, native) = pair();
            let port = NativePort::new(native.try_clone().unwrap(), native).unwrap();
            send(&mut extension, &json!({"type": "hello", "version": 1}));
            port.hello().unwrap();
            let stopped = port.stopped.clone();
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let address = listener.local_addr().unwrap();
            let directory = temporary_directory();
            let descriptor = Descriptor {
                version: 1,
                port: address.port(),
                token: random_token(),
            };
            let discovery =
                Discovery::publish(&directory, &descriptor, &AtomicBool::new(false)).unwrap();
            let server = thread::spawn(move || {
                let _discovery = discovery;
                serve(listener, &port, &descriptor.token)
            });
            Self {
                extension,
                directory,
                address,
                stopped,
                server: Some(server),
            }
        }

        fn path(&self) -> PathBuf {
            self.directory.join("connection.json")
        }

        fn request(&self, cancel: Arc<AtomicBool>) -> JoinHandle<BridgeResult<Vec<u8>>> {
            let path = self.path();
            thread::spawn(move || snapshot_from(&path, &cancel))
        }

        fn reply(&mut self, id: u64, value: &str) {
            let mut cookie = cookie();
            cookie.value = value.into();
            send(
                &mut self.extension,
                &json!({ "type": "cookies", "id": id, "cookies": [cookie] }),
            );
        }

        fn disconnect(&mut self) {
            let _ = self.extension.shutdown(Shutdown::Both);
            self.stopped.store(true, Ordering::Release);
            if let Some(server) = self.server.take() {
                server.join().unwrap().unwrap();
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.disconnect();
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn browser_image_names_map_named_sources_only() {
        use crate::stream::CookieSource;
        assert_eq!(
            browser_image_name(&CookieSource::Chrome),
            Some("chrome.exe")
        );
        assert_eq!(browser_image_name(&CookieSource::Edge), Some("msedge.exe"));
        assert_eq!(browser_image_name(&CookieSource::Brave), Some("brave.exe"));
        assert_eq!(
            browser_image_name(&CookieSource::Firefox),
            Some("firefox.exe")
        );
        for source in [
            CookieSource::DefaultBrowser,
            CookieSource::ConnectedBrowser,
            CookieSource::File(std::path::PathBuf::new()),
            CookieSource::None,
        ] {
            assert_eq!(browser_image_name(&source), None);
        }
    }

    #[test]
    fn tasklist_csv_output_detects_the_image_name() {
        let output = "\"chrome.exe\",\"1234\",\"Console\",\"1\",\"1,234 K\"\r\n\"chrome.exe\",\"5678\",\"Console\",\"1\",\"9,876 K\"\r\n";
        assert!(tasklist_has_image(output, "chrome.exe"));
        assert!(tasklist_has_image(output, "CHROME.EXE"));
        assert!(!tasklist_has_image(output, "msedge.exe"));
        assert!(!tasklist_has_image(
            "INFO: No tasks are running which match the specified criteria.\r\n",
            "chrome.exe"
        ));
        assert!(!tasklist_has_image(
            "\"mychrome.exe\",\"1\",\"Console\",\"1\",\"1 K\"\r\n",
            "chrome.exe"
        ));
        assert!(!tasklist_has_image("", "chrome.exe"));
    }

    #[test]
    fn only_connector_availability_failures_allow_cached_sessions() {
        for failure in [
            Failure::Disconnected,
            Failure::Timeout,
            Failure::CookiesUnavailable,
        ] {
            assert!(failure.cache_fallback_allowed());
        }
        for failure in [
            Failure::Cancelled,
            Failure::InvalidResponse,
            Failure::SignInRequired,
        ] {
            assert!(!failure.cache_fallback_allowed());
        }
    }

    #[test]
    fn framing_bounds_partial_io_malformed_data_and_cancellation() {
        struct Partial(Cursor<Vec<u8>>);
        impl Read for Partial {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                let length = bytes.len().min(1);
                self.0.read(&mut bytes[..length])
            }
        }
        let mut wire = Vec::new();
        write_frame(
            &mut wire,
            &json!({"type":"hello", "version":1}),
            MESSAGE_LIMIT,
            || Ok(()),
        )
        .unwrap();
        let length = u32::from_ne_bytes(wire[..4].try_into().unwrap()) as usize;
        assert_eq!(length, wire.len() - 4);
        let bytes = read_frame(
            &mut Partial(Cursor::new(wire.clone())),
            MESSAGE_LIMIT,
            || Ok(()),
        )
        .unwrap();
        assert!(matches!(
            serde_json::from_slice::<NativeMessage>(&bytes).unwrap(),
            NativeMessage::Hello { version: 1 }
        ));
        for bytes in [
            vec![],
            vec![1, 0],
            0_u32.to_ne_bytes().to_vec(),
            ((MESSAGE_LIMIT + 1) as u32).to_ne_bytes().to_vec(),
            wire[..wire.len() - 1].to_vec(),
        ] {
            assert!(read_frame(&mut Cursor::new(bytes), MESSAGE_LIMIT, || Ok(())).is_err());
        }
        assert!(write_frame(&mut Vec::new(), &"synthetic", 1, || Ok(())).is_err());
        assert!(
            read_frame(&mut Cursor::new(wire.clone()), MESSAGE_LIMIT, || tick(
                &AtomicBool::new(true),
                Instant::now() + POLL
            ))
            .is_err()
        );
        assert!(
            write_frame(&mut Vec::new(), &"synthetic", MESSAGE_LIMIT, || tick(
                &AtomicBool::new(false),
                Instant::now()
            ))
            .is_err()
        );
        let mut full = (MESSAGE_LIMIT as u32).to_ne_bytes().to_vec();
        full.resize(MESSAGE_LIMIT + 4, b' ');
        assert_eq!(
            read_frame(&mut Cursor::new(full), MESSAGE_LIMIT, || Ok(()))
                .unwrap()
                .len(),
            MESSAGE_LIMIT
        );
    }

    #[test]
    fn cookie_scope_flags_session_and_expiry_survive_netscape_conversion() {
        let mut scoped = cookie();
        scoped.domain = "www.youtube.com".into();
        scoped.path = "/watch".into();
        scoped.name = "preference".into();
        scoped.secure = false;
        scoped.http_only = false;
        scoped.host_only = true;
        scoped.session = false;
        scoped.expiration_date = Some(1234);
        let bytes = netscape(&[cookie(), scoped], 1000).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), "# Netscape HTTP Cookie File\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\nwww.youtube.com\tFALSE\t/watch\tFALSE\t1234\tpreference\tsynthetic\n");
        for name in ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"] {
            let mut auth = cookie();
            auth.name = name.into();
            assert!(netscape(&[auth], 1000).is_ok());
        }
    }

    #[test]
    fn cookies_reject_other_domains_injection_bounds_and_unusable_sessions() {
        for domain in [
            "google.com",
            "googlevideo.com",
            "evilyoutube.com",
            "youtube.com.evil.test",
            "..youtube.com",
            "bad-.youtube.com",
        ] {
            let mut invalid = cookie();
            invalid.domain = domain.into();
            assert_eq!(
                netscape(&[invalid], 1000).err(),
                Some(Failure::InvalidResponse)
            );
        }
        for (field, value) in [
            ("domain", ".youtube.com\tinjection"),
            ("path", "/\ninjection"),
            ("name", "name=value"),
            ("value", "synthetic\r\ninjection"),
            ("path", "/path;injection"),
        ] {
            let mut value_json = serde_json::to_value(cookie()).unwrap();
            value_json[field] = value.into();
            let invalid: BrowserCookie = serde_json::from_value(value_json).unwrap();
            assert_eq!(
                netscape(&[invalid], 1000).err(),
                Some(Failure::InvalidResponse)
            );
        }
        let mut large = cookie();
        large.value = "s".repeat(8193);
        assert_eq!(
            netscape(&[large], 1000).err(),
            Some(Failure::InvalidResponse)
        );
        let too_many: Vec<_> = (0..=COOKIE_COUNT_LIMIT).map(|_| cookie()).collect();
        assert_eq!(
            netscape(&too_many, 1000).err(),
            Some(Failure::InvalidResponse)
        );
        let mut expired = cookie();
        expired.session = false;
        expired.expiration_date = Some(999);
        assert_eq!(
            netscape(&[expired], 1000).err(),
            Some(Failure::SignInRequired)
        );
        for domain in ["music.youtube.com", "youtube.com"] {
            let mut host = cookie();
            host.host_only = true;
            host.domain = domain.into();
            assert_eq!(netscape(&[host], 1000).err(), Some(Failure::SignInRequired));
        }
        let mut empty = cookie();
        empty.value.clear();
        assert_eq!(
            netscape(&[empty], 1000).err(),
            Some(Failure::SignInRequired)
        );
        assert_eq!(netscape(&[], 1000).err(), Some(Failure::SignInRequired));
    }

    #[test]
    fn native_json_requires_exact_cookie_types_and_protocol_fields() {
        for (field, bad) in [
            ("secure", json!("true")),
            ("httpOnly", json!(0)),
            ("hostOnly", json!(null)),
            ("session", json!(1)),
            ("name", json!([])),
            ("value", json!(false)),
            ("expirationDate", json!(1.5)),
            ("expirationDate", json!(null)),
            ("expirationDate", json!(-1)),
            ("partitionKey", json!({})),
        ] {
            let mut invalid = serde_json::to_value(cookie()).unwrap();
            invalid[field] = bad;
            let message = json!({"type":"cookies", "id":1, "cookies":[invalid]});
            assert!(
                serde_json::from_value::<NativeMessage>(message).is_err(),
                "{field}"
            );
        }
        for message in [
            json!({"type":"hello", "version":"1"}),
            json!({"type":"hello", "version":1, "extra":true}),
            json!({"type":"cookies", "id":1.5, "cookies":[]}),
            json!({"type":"error", "id":1, "code":"unknown"}),
        ] {
            assert!(serde_json::from_value::<NativeMessage>(message).is_err());
        }
    }

    #[test]
    fn fresh_snapshot_for_each_request_and_late_cancelled_reply_is_discarded() {
        let mut fixture = Fixture::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let first = fixture.request(cancel.clone());
        let request = receive(&mut fixture.extension);
        assert_eq!(request["type"], "cookies");
        let first_id = request["id"].as_u64().unwrap();
        cancel.store(true, Ordering::Release);
        assert_eq!(first.join().unwrap().err(), Some(Failure::Cancelled));
        let second = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        let second_id = request["id"].as_u64().unwrap();
        assert!(second_id > first_id);
        fixture.reply(first_id, "synthetic-stale");
        fixture.reply(second_id, "synthetic-current");
        let bytes = String::from_utf8(second.join().unwrap().unwrap()).unwrap();
        assert!(bytes.contains("synthetic-current"));
        assert!(!bytes.contains("synthetic-stale"));
        let third = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        let third_id = request["id"].as_u64().unwrap();
        assert!(third_id > second_id);
        fixture.reply(third_id, "synthetic-next");
        assert!(String::from_utf8(third.join().unwrap().unwrap())
            .unwrap()
            .contains("synthetic-next"));
        assert_eq!(fs::read_dir(&fixture.directory).unwrap().count(), 1);
    }

    #[test]
    fn capability_is_required_before_the_extension_is_asked_for_cookies() {
        let mut fixture = Fixture::new();
        for request in [
            json!({"token":"wrong"}),
            json!({"token":"wrong", "url":"https://youtube.com"}),
        ] {
            let mut socket = TcpStream::connect(fixture.address).unwrap();
            send(&mut socket, &request);
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        }
        fixture.extension.set_nonblocking(true).unwrap();
        assert_eq!(
            fixture.extension.peek(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        fixture.extension.set_nonblocking(false).unwrap();
        let client = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        assert_eq!(request["id"], 1);
        fixture.reply(1, "synthetic");
        assert!(client.join().unwrap().is_ok());
    }

    #[test]
    fn unavailable_signed_out_malformed_and_disconnected_responses_fail_closed() {
        let mut fixture = Fixture::new();
        let client = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        send(
            &mut fixture.extension,
            &json!({"type":"error", "id":request["id"], "code":"cookies_unavailable"}),
        );
        assert_eq!(
            client.join().unwrap().err(),
            Some(Failure::CookiesUnavailable)
        );
        let client = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        send(
            &mut fixture.extension,
            &json!({"type":"cookies", "id":request["id"], "cookies":[]}),
        );
        assert_eq!(client.join().unwrap().err(), Some(Failure::SignInRequired));
        let client = fixture.request(Arc::new(AtomicBool::new(false)));
        let request = receive(&mut fixture.extension);
        send(
            &mut fixture.extension,
            &json!({"type":"cookies", "id":request["id"], "cookies":[{"domain":false}]}),
        );
        assert_eq!(client.join().unwrap().err(), Some(Failure::Disconnected));
        fixture.disconnect();
        assert!(!fixture.path().exists());
    }

    #[test]
    fn browser_disconnect_during_a_request_removes_discovery_and_releases_the_client() {
        let mut fixture = Fixture::new();
        let client = fixture.request(Arc::new(AtomicBool::new(false)));
        receive(&mut fixture.extension);
        let started = Instant::now();
        fixture.extension.shutdown(Shutdown::Both).unwrap();
        assert_eq!(client.join().unwrap().err(), Some(Failure::Disconnected));
        fixture.server.take().unwrap().join().unwrap().unwrap();
        assert!(!fixture.path().exists());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn incomplete_native_frames_and_cookie_waits_have_deadlines() {
        let (mut extension, native) = pair();
        let port = NativePort::new(native.try_clone().unwrap(), native).unwrap();
        send(&mut extension, &json!({"type":"hello", "version":1}));
        port.hello().unwrap();
        let (_client, server) = pair();
        server.set_nonblocking(true).unwrap();
        // a partial native frame cannot hold a playback request open indefinitely.
        extension.write_all(&100_u32.to_ne_bytes()).unwrap();
        extension.write_all(b"{").unwrap();
        let start = Instant::now();
        assert_eq!(
            port.cookies(1, &server, Instant::now() + POLL).err(),
            Some(Failure::Timeout)
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        extension.shutdown(Shutdown::Both).unwrap();
    }

    #[test]
    fn descriptor_is_bounded_private_and_cleanup_preserves_a_replacement() {
        let directory = temporary_directory();
        let descriptor = Descriptor {
            version: 1,
            port: 1234,
            token: random_token(),
        };
        let discovery =
            Discovery::publish(&directory, &descriptor, &AtomicBool::new(false)).unwrap();
        let path = discovery.path.clone();
        assert!(read_file(&path, DESCRIPTOR_LIMIT).unwrap().len() < DESCRIPTOR_LIMIT);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        #[cfg(windows)]
        assert_private_acl(&directory);
        let replacement = Discovery::publish(
            &directory,
            &Descriptor {
                version: 1,
                port: 1235,
                token: random_token(),
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        drop(discovery);
        assert!(path.exists());
        drop(replacement);
        assert!(!path.exists());
        fs::write(&path, vec![b' '; DESCRIPTOR_LIMIT + 1]).unwrap();
        assert_eq!(
            snapshot_from(&path, &AtomicBool::new(false)).err(),
            Some(Failure::InvalidResponse)
        );
        assert_eq!(
            snapshot_from(&path, &AtomicBool::new(true)).err(),
            Some(Failure::Cancelled)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    fn assert_private_acl(path: &Path) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Security::{
            GetFileSecurityW, GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
        };
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut buffer = [0_usize; 1024];
        let mut needed = 0;
        let descriptor = buffer.as_mut_ptr().cast();
        assert_ne!(
            unsafe {
                GetFileSecurityW(
                    name.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    descriptor,
                    std::mem::size_of_val(&buffer) as u32,
                    &mut needed,
                )
            },
            0
        );
        let mut acl: *mut ACL = std::ptr::null_mut();
        let (mut present, mut defaulted) = (0, 0);
        assert_ne!(
            unsafe {
                GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted)
            },
            0
        );
        assert_eq!(present, 1);
        assert!(!acl.is_null());
        assert_eq!(unsafe { (*acl).AceCount }, 1);
    }

    #[cfg(windows)]
    #[test]
    fn only_one_profile_host_can_publish_for_the_same_user() {
        let directory = temporary_directory();
        let first = single_host(&directory).unwrap();
        assert!(single_host(&directory).is_err());
        drop(first);
        assert!(single_host(&directory).is_ok());
    }
}
