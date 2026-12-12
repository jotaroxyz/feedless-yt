use serde::Serialize;
use std::{
    io::{Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

// activity types (Discord.ActivityTypes): Playing=0, Streaming=1,
// Listening=2, Watching=3. older GameSDK docs listed Watching=2, which
// current clients render as Listening; 3 is the value they map to Watching.
pub(crate) const ACTIVITY_TYPE_PLAYING: u32 = 0;
pub(crate) const ACTIVITY_TYPE_WATCHING: u32 = 3;

pub(crate) const LOGO_LIGHT_KEY: &str = "logo_light";
pub(crate) const LOGO_DARK_KEY: &str = "logo_dark";
pub(crate) const SLEEPING_KEY: &str = "sleeping";

pub(crate) const AFK_AFTER: Duration = Duration::from_secs(300);

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const MAX_PAYLOAD: usize = 1_000_000;

pub(crate) fn logo_key(dark: bool) -> &'static str {
    if dark {
        LOGO_LIGHT_KEY
    } else {
        LOGO_DARK_KEY
    }
}

pub(crate) fn is_sleeping(last_input: Option<Instant>, now: Instant) -> bool {
    last_input.is_some_and(|last| now.duration_since(last) >= AFK_AFTER)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) report_ms: i64,
    pub(crate) position_secs: u64,
    pub(crate) duration_secs: u64,
    pub(crate) paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoSnap {
    pub(crate) title: String,
    pub(crate) channel: String,
    pub(crate) video_id: String,
    pub(crate) thumbnail_url: Option<String>,
    pub(crate) anchor: Option<Anchor>,
    pub(crate) opened_ms: i64,
    pub(crate) duration_secs: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub(crate) dark: bool,
    pub(crate) client_id: String,
    pub(crate) now_ms: i64,
    pub(crate) video: Option<VideoSnap>,
    pub(crate) settings_visible: bool,
    pub(crate) sleeping: bool,
    pub(crate) main_since_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Timestamps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) end: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Assets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) large_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) small_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) small_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Activity {
    #[serde(rename = "type")]
    pub(crate) activity_type: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) timestamps: Option<Timestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) assets: Option<Assets>,
    pub(crate) instance: bool,
}

fn truncate128(text: &str) -> String {
    if text.len() <= 128 {
        return text.to_owned();
    }
    let mut end = 128;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn non_empty_truncated(text: &str) -> Option<String> {
    let truncated = truncate128(text);
    (!truncated.is_empty()).then_some(truncated)
}

// Discord throttles SET_ACTIVITY (~15s per client in practice, less in
// docs), so rapid text-only changes queue behind the throttler and make
// every later swap lag; dots are cosmetic, cycling every 4s.
pub(crate) fn animated_dots(now_ms: i64) -> &'static str {
    ["", ".", "..", "..."][(now_ms / 4000).rem_euclid(4) as usize]
}

fn strip_trailing_dots(state: &str) -> &str {
    state.trim_end_matches('.')
}

// identity change deserving an immediate send despite the cooldown:
// type/details/state (dots stripped)/assets/timestamps-presence differ.
// timestamps values themselves and dot-only state changes are cosmetic.
fn priority_change(prev: &Option<Option<Activity>>, next: &Option<Activity>) -> bool {
    let Some(prev_activity) = prev.as_ref() else {
        return true;
    };
    match (prev_activity, next) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(previous), Some(current)) => {
            previous.activity_type != current.activity_type
                || previous.details != current.details
                || previous.state.as_deref().map(strip_trailing_dots)
                    != current.state.as_deref().map(strip_trailing_dots)
                || previous.assets != current.assets
                || previous.timestamps.is_some() != current.timestamps.is_some()
                || previous.instance != current.instance
        }
    }
}

fn valid_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

// discord's mp proxy takes the external URL percent-encoded as a single
// path segment: keep unreserved [A-Za-z0-9._~-], encode everything else
// (including ':' and '/') as uppercase %XX.
fn percent_encode_url(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'~' | b'-' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn mp_external(client_id: &str, raw_url: &str) -> String {
    format!("mp:external/{client_id}/{}", percent_encode_url(raw_url))
}

fn external_thumbnail(client_id: &str, thumbnail_url: &str) -> Option<String> {
    let mut url = Url::parse(thumbnail_url).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || !(host == "ytimg.com" || host.ends_with(".ytimg.com") || host == "img.youtube.com")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(mp_external(client_id, url.as_str()))
}

fn video_large_image(
    client_id: &str,
    thumbnail_url: Option<&str>,
    video_id: &str,
    dark: bool,
) -> String {
    // canonical first: stored feed URLs may be vi_webp/maxresdefault or
    // signed variants Discord's mp proxy rejects (blank large image).
    if valid_video_id(video_id) {
        return mp_external(
            client_id,
            &format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg"),
        );
    }
    if let Some(url) = thumbnail_url.and_then(|url| external_thumbnail(client_id, url)) {
        return url;
    }
    logo_key(dark).to_owned()
}

fn video_timestamps(video: &VideoSnap, _now_ms: i64) -> Option<Timestamps> {
    match video.anchor {
        // paused: omit timestamps entirely (no bar, no warp on resend);
        // presence text stays. playing anchors below keep the bar.
        Some(anchor) if anchor.paused => None,
        Some(anchor) => {
            let report = anchor.report_ms;
            let start = report - (anchor.position_secs as i64) * 1000;
            let end = if anchor.duration_secs > anchor.position_secs {
                Some(start + (anchor.duration_secs as i64) * 1000)
            } else if anchor.duration_secs == anchor.position_secs && anchor.duration_secs > 0 {
                Some(report)
            } else {
                None
            };
            Some(Timestamps {
                start: Some(start),
                end,
            })
        }
        None => Some(Timestamps {
            start: Some(video.opened_ms),
            end: video
                .duration_secs
                .map(|duration| video.opened_ms + (duration as i64) * 1000),
        }),
    }
}

pub(crate) fn build_activity(snapshot: &Snapshot) -> Activity {
    if let Some(video) = &snapshot.video {
        return Activity {
            activity_type: ACTIVITY_TYPE_WATCHING,
            details: non_empty_truncated(&video.title),
            state: non_empty_truncated(&video.channel),
            timestamps: video_timestamps(video, snapshot.now_ms),
            assets: Some(Assets {
                large_image: Some(video_large_image(
                    &snapshot.client_id,
                    video.thumbnail_url.as_deref(),
                    &video.video_id,
                    snapshot.dark,
                )),
                large_text: Some("Now watching".into()),
                small_image: Some(logo_key(snapshot.dark).into()),
                small_text: Some("Feedless".into()),
            }),
            instance: false,
        };
    }
    let base = if snapshot.sleeping {
        "Sleeping"
    } else if snapshot.settings_visible {
        "In settings"
    } else {
        "Scrolling"
    };
    Activity {
        activity_type: ACTIVITY_TYPE_PLAYING,
        details: Some("Exploring their feed".into()),
        state: Some(format!("{base}{}", animated_dots(snapshot.now_ms))),
        timestamps: Some(Timestamps {
            start: Some(snapshot.main_since_ms),
            end: None,
        }),
        assets: Some(Assets {
            large_image: Some(logo_key(snapshot.dark).into()),
            large_text: Some("Feedless".into()),
            small_image: snapshot.sleeping.then(|| SLEEPING_KEY.to_owned()),
            small_text: snapshot.sleeping.then(|| "Idle".to_owned()),
        }),
        instance: false,
    }
}

pub(crate) fn encode_frame(opcode: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

fn write_frame(stream: &mut impl Write, opcode: u32, payload: &[u8]) -> std::io::Result<()> {
    stream.write_all(&encode_frame(opcode, payload))?;
    stream.flush()
}

fn handshake_json(client_id: &str) -> String {
    serde_json::json!({ "v": 1, "client_id": client_id }).to_string()
}

fn set_activity_json(pid: u32, activity: Option<&Activity>, nonce: u64) -> String {
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity.map(|value| serde_json::to_value(value).unwrap_or(serde_json::Value::Null)),
        },
        "nonce": nonce.to_string(),
    })
    .to_string()
}

#[cfg(windows)]
type PipeStream = std::fs::File;
#[cfg(unix)]
type PipeStream = std::os::unix::net::UnixStream;

#[cfg(windows)]
fn connect_pipe(index: u32) -> std::io::Result<PipeStream> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!(r"\\.\pipe\discord-ipc-{index}"))
}

#[cfg(unix)]
fn connect_pipe(index: u32) -> std::io::Result<PipeStream> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("TMPDIR").filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "/tmp".into());
    let path = std::path::Path::new(&base).join(format!("discord-ipc-{index}"));
    PipeStream::connect(path)
}

#[cfg(not(any(windows, unix)))]
fn connect_pipe(_index: u32) -> std::io::Result<PipeStream> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}

#[cfg(windows)]
fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    stream.try_clone()
}

#[cfg(unix)]
fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    stream.try_clone()
}

#[cfg(not(any(windows, unix)))]
fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    let _ = stream;
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}

struct Connection {
    writer: Arc<Mutex<PipeStream>>,
    ready: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameAction {
    Pong,
    Close,
    None,
}

// pure frame classification, testable without a pipe: Discord's READY
// dispatch arrives as cmd:"DISPATCH", evt:"READY" (not cmd:"READY").
fn classify_frame(opcode: u32, payload: &[u8], ready: &AtomicBool) -> FrameAction {
    match opcode {
        OP_PING => FrameAction::Pong,
        OP_CLOSE => FrameAction::Close,
        OP_FRAME => {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(payload) {
                let is_dispatch = value.get("cmd").and_then(|cmd| cmd.as_str()) == Some("DISPATCH");
                let is_ready = value.get("evt").and_then(|evt| evt.as_str()) == Some("READY");
                if is_dispatch && is_ready {
                    ready.store(true, Ordering::Relaxed);
                }
            }
            FrameAction::None
        }
        _ => FrameAction::None,
    }
}

#[cfg(windows)]
fn set_pipe_poll(_reader: &PipeStream) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_pipe_poll(stream: &PipeStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(50)))
}

#[cfg(not(any(windows, unix)))]
fn set_pipe_poll(_stream: &PipeStream) -> std::io::Result<()> {
    Ok(())
}

#[cfg(windows)]
enum Poll {
    Data,
    Empty,
    Gone,
}

// windows named pipes have no std read timeout; PeekNamedPipe reports
// buffered bytes, and returns failure once the peer has closed.
#[cfg(windows)]
fn pipe_poll(reader: &PipeStream) -> Poll {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    let mut avail: u32 = 0;
    let ok = unsafe {
        PeekNamedPipe(
            reader.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut avail,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Poll::Gone
    } else if avail > 0 {
        Poll::Data
    } else {
        Poll::Empty
    }
}

fn read_exact_cancellable(reader: &mut PipeStream, buf: &mut [u8], cancel: &AtomicBool) -> bool {
    let mut filled = 0usize;
    while filled < buf.len() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        #[cfg(windows)]
        {
            match pipe_poll(reader) {
                Poll::Data => {}
                Poll::Empty => {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                }
                Poll::Gone => return false,
            }
        }
        match reader.read(&mut buf[filled..]) {
            Ok(0) => return false,
            Ok(n) => filled += n,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                #[cfg(unix)]
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) if matches!(error.kind(), std::io::ErrorKind::Interrupted) => {}
            Err(_) => return false,
        }
    }
    true
}

fn spawn_reader(
    mut reader: PipeStream,
    writer: Arc<Mutex<PipeStream>>,
    ready: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
) {
    let _ = set_pipe_poll(&reader);
    thread::spawn(move || {
        loop {
            let mut header = [0u8; 8];
            if !read_exact_cancellable(&mut reader, &mut header, &cancel) {
                break;
            }
            let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
            let length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            if length > MAX_PAYLOAD {
                break;
            }
            let mut payload = vec![0u8; length];
            if !read_exact_cancellable(&mut reader, &mut payload, &cancel) {
                break;
            }
            match classify_frame(opcode, &payload, &ready) {
                FrameAction::Pong => {
                    let Ok(mut stream) = writer.lock() else {
                        break;
                    };
                    if write_frame(&mut *stream, OP_PONG, &payload).is_err() {
                        break;
                    }
                }
                FrameAction::Close => break,
                FrameAction::None => {}
            }
        }
        dead.store(true, Ordering::Relaxed);
    });
}

fn drain_latest(rx: &Receiver<Option<Activity>>, desired: &mut Option<Activity>) -> bool {
    let mut updated = false;
    while let Ok(value) = rx.try_recv() {
        *desired = value;
        updated = true;
    }
    updated
}

pub(crate) struct Handle {
    tx: Sender<Option<Activity>>,
}

impl Handle {
    pub(crate) fn new(client_id: String) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || run_worker(rx, client_id));
        Self { tx }
    }

    pub(crate) fn set(&self, activity: Option<Activity>) {
        let _ = self.tx.send(activity);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // best-effort clear; the worker also clears on disconnect.
        let _ = self.tx.send(None);
    }
}

fn run_worker(rx: Receiver<Option<Activity>>, client_id: String) {
    let pid = std::process::id();
    let mut desired: Option<Activity> = None;
    let mut dirty = false;
    let mut connection: Option<Connection> = None;
    let mut sent: Option<Option<Activity>> = None;
    let mut last_send: Option<Instant> = None;
    let mut nonce: u64 = 1;
    let mut backoff_ms: u64 = 250;
    let mut next_attempt = Instant::now();

    loop {
        match rx.recv_timeout(Duration::from_millis(15)) {
            Ok(value) => {
                desired = value;
                dirty = true;
                if drain_latest(&rx, &mut desired) {
                    dirty = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(conn) = &connection {
                    if conn.ready.load(Ordering::Relaxed) && !conn.dead.load(Ordering::Relaxed) {
                        if let Ok(mut stream) = conn.writer.lock() {
                            let _ = write_frame(
                                &mut *stream,
                                OP_FRAME,
                                set_activity_json(pid, None, nonce).as_bytes(),
                            );
                        }
                    }
                    conn.cancel.store(true, Ordering::Relaxed);
                }
                break;
            }
        }

        if connection
            .as_ref()
            .is_some_and(|conn| conn.dead.load(Ordering::Relaxed))
        {
            if let Some(old) = connection.take() {
                old.cancel.store(true, Ordering::Relaxed);
            }
            sent = None;
            next_attempt = Instant::now() + Duration::from_millis(backoff_ms);
            backoff_ms = (backoff_ms * 2).min(30_000);
        }

        if connection.is_none() && Instant::now() >= next_attempt {
            match try_connect(&client_id, &rx, &mut desired, &mut dirty) {
                Some(conn) => {
                    connection = Some(conn);
                    sent = None;
                    backoff_ms = 250;
                    crate::logging::debug("Discord presence: connected");
                }
                None => {
                    next_attempt = Instant::now() + Duration::from_millis(backoff_ms);
                    backoff_ms = (backoff_ms * 2).min(30_000);
                }
            }
        }

        let Some(conn) = &connection else {
            continue;
        };
        if !conn.ready.load(Ordering::Relaxed) || conn.dead.load(Ordering::Relaxed) {
            continue;
        }
        if !dirty && sent.as_ref() == Some(&desired) {
            continue;
        }
        let in_cooldown = last_send.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if in_cooldown && !priority_change(&sent, &desired) {
            continue;
        }
        let payload = set_activity_json(pid, desired.as_ref(), nonce);
        nonce += 1;
        match conn.writer.lock() {
            Ok(mut stream) => match write_frame(&mut *stream, OP_FRAME, payload.as_bytes()) {
                Ok(()) => {
                    sent = Some(desired.clone());
                    dirty = false;
                    last_send = Some(Instant::now());
                }
                Err(_) => {
                    conn.dead.store(true, Ordering::Relaxed);
                }
            },
            Err(_) => {
                conn.dead.store(true, Ordering::Relaxed);
            }
        }
    }
    crate::logging::debug("Discord presence: stopped");
}

fn try_connect(
    client_id: &str,
    rx: &Receiver<Option<Activity>>,
    desired: &mut Option<Activity>,
    dirty: &mut bool,
) -> Option<Connection> {
    for index in 0..10 {
        let Ok(stream) = connect_pipe(index) else {
            continue;
        };
        let Ok(reader) = clone_stream(&stream) else {
            continue;
        };
        let writer = Arc::new(Mutex::new(stream));
        let ready = Arc::new(AtomicBool::new(false));
        let dead = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        spawn_reader(
            reader,
            writer.clone(),
            ready.clone(),
            dead.clone(),
            cancel.clone(),
        );
        let abort = |writer: &Arc<Mutex<PipeStream>>, dead: &AtomicBool, cancel: &AtomicBool| {
            'abort: {
                // terminate the reader blocked on this attempt before retrying,
                // otherwise each failed handshake leaks a reader thread/handle.
                cancel.store(true, Ordering::Relaxed);
                if let Ok(stream) = writer.lock() {
                    #[cfg(unix)]
                    {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = &*stream;
                    }
                    break 'abort;
                }
                dead.store(true, Ordering::Relaxed);
            }
        };
        {
            let Ok(mut stream) = writer.lock() else {
                abort(&writer, &dead, &cancel);
                continue;
            };
            if write_frame(
                &mut *stream,
                OP_HANDSHAKE,
                handshake_json(client_id).as_bytes(),
            )
            .is_err()
            {
                drop(stream);
                abort(&writer, &dead, &cancel);
                continue;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut succeeded = false;
        loop {
            if ready.load(Ordering::Relaxed) {
                succeeded = true;
                break;
            }
            if dead.load(Ordering::Relaxed) || Instant::now() >= deadline {
                break;
            }
            if drain_latest(rx, desired) {
                *dirty = true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if succeeded {
            return Some(Connection {
                writer,
                ready,
                dead,
                cancel,
            });
        }
        abort(&writer, &dead, &cancel);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            dark: true,
            client_id: "12345678901234567".into(),
            now_ms: 10_000,
            video: None,
            settings_visible: false,
            sleeping: false,
            main_since_ms: 2_000,
        }
    }

    fn video_snapshot() -> (Snapshot, VideoSnap) {
        let video = VideoSnap {
            title: "A title".into(),
            channel: "A channel".into(),
            video_id: "Abc_-012345".into(),
            thumbnail_url: Some("https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg".into()),
            anchor: None,
            opened_ms: 1_000,
            duration_secs: Some(100),
        };
        let mut snap = snapshot();
        snap.video = Some(video.clone());
        (snap, video)
    }

    #[test]
    fn frame_encoding_is_little_endian_opcode_then_length() {
        assert_eq!(
            encode_frame(0, b"hi"),
            vec![0, 0, 0, 0, 2, 0, 0, 0, b'h', b'i']
        );
        assert_eq!(encode_frame(1, &[]), vec![1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn handshake_and_set_activity_json_shapes() {
        let handshake: serde_json::Value =
            serde_json::from_str(&handshake_json("12345678901234567")).unwrap();
        assert_eq!(handshake["v"], 1);
        assert_eq!(handshake["client_id"], "12345678901234567");

        let (mut snap, _) = video_snapshot();
        let activity = build_activity(&snap);
        let payload: serde_json::Value =
            serde_json::from_str(&set_activity_json(42, Some(&activity), 7)).unwrap();
        assert_eq!(payload["cmd"], "SET_ACTIVITY");
        assert_eq!(payload["args"]["pid"], 42);
        assert_eq!(payload["nonce"], "7");
        assert_eq!(payload["args"]["activity"]["type"], 3);
        snap.video = None;
        let main = build_activity(&snap);
        let payload: serde_json::Value =
            serde_json::from_str(&set_activity_json(42, Some(&main), 8)).unwrap();
        assert_eq!(payload["args"]["activity"]["type"], 0);
        let cleared: serde_json::Value =
            serde_json::from_str(&set_activity_json(42, None, 9)).unwrap();
        assert!(cleared["args"]["activity"].is_null());
    }

    #[test]
    fn video_activity_uses_watching_thumbnail_and_logo_small_image() {
        let (snap, _) = video_snapshot();
        let activity = build_activity(&snap);
        assert_eq!(activity.activity_type, ACTIVITY_TYPE_WATCHING);
        assert_eq!(activity.details.as_deref(), Some("A title"));
        assert_eq!(activity.state.as_deref(), Some("A channel"));
        let value = serde_json::to_value(&activity).unwrap();
        assert_eq!(value["instance"], false);
        assert_eq!(value["timestamps"]["start"], 1_000);
        assert_eq!(value["timestamps"]["end"], 101_000);
        // canonical mqdefault wins over the stored hqdefault URL.
        assert_eq!(
            value["assets"]["large_image"],
            "mp:external/12345678901234567/https%3A%2F%2Fi.ytimg.com%2Fvi%2FAbc_-012345%2Fmqdefault.jpg"
        );
        assert_eq!(value["assets"]["small_image"], LOGO_LIGHT_KEY);
        assert_eq!(value["assets"]["small_text"], "Feedless");
    }

    #[test]
    fn video_timestamps_follow_playing_anchor() {
        let (mut snap, mut video) = video_snapshot();
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 10,
            duration_secs: 100,
            paused: false,
        });
        snap.video = Some(video);
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(40_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, Some(140_000));
    }

    #[test]
    fn video_timestamps_paused_anchor_omits_timestamps() {
        let (mut snap, mut video) = video_snapshot();
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 10,
            duration_secs: 100,
            paused: true,
        });
        snap.video = Some(video.clone());
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps, None);
        let value = serde_json::to_value(&activity).unwrap();
        assert!(value.get("timestamps").is_none());
        assert_eq!(activity.details.as_deref(), Some("A title"));
        // resending later at a different now_ms must not warp anything:
        // rebuilding the same paused snapshot is identical.
        snap.now_ms = 999_999;
        let rebuilt = build_activity(&snap);
        assert_eq!(rebuilt, activity);
        // playing anchor at finished position still ends at report time.
        video.anchor = Some(Anchor {
            report_ms: 50_000,
            position_secs: 100,
            duration_secs: 100,
            paused: false,
        });
        snap.video = Some(video);
        let activity = build_activity(&snap);
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(-50_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, Some(50_000));
    }

    #[test]
    fn percent_encode_url_keeps_unreserved_and_uppercases_hex() {
        assert_eq!(percent_encode_url("Az09._~-"), "Az09._~-");
        assert_eq!(
            percent_encode_url("https://i.ytimg.com/vi/x.jpg"),
            "https%3A%2F%2Fi.ytimg.com%2Fvi%2Fx.jpg"
        );
        assert_eq!(percent_encode_url("a b?c=d"), "a%20b%3Fc%3Dd");
        assert_eq!(
            mp_external("123", "https://i.ytimg.com/vi/x.jpg"),
            "mp:external/123/https%3A%2F%2Fi.ytimg.com%2Fvi%2Fx.jpg"
        );
    }

    #[test]
    fn truncation_is_128_bytes_on_char_boundaries() {
        assert_eq!(truncate128(&"a".repeat(200)).len(), 128);
        let unicode = truncate128(&"é".repeat(100));
        assert_eq!(unicode.len(), 128);
        assert_eq!(unicode.chars().count(), 64);
        // 127 ascii + one 4-byte emoji straddling the limit: drop the emoji.
        let mixed = format!("{}🎬", "a".repeat(127));
        let truncated = truncate128(&mixed);
        assert_eq!(truncated.len(), 127);
    }

    #[test]
    fn external_thumbnail_requires_ytimg_https_and_strips_query() {
        assert_eq!(
            external_thumbnail(
                "12345678901234567",
                "https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg?sqp=secret#frag"
            )
            .as_deref(),
            Some("mp:external/12345678901234567/https%3A%2F%2Fi.ytimg.com%2Fvi%2FAbc_-012345%2Fhqdefault.jpg")
        );
        for url in [
            "http://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg",
            "https://example.com/vi/Abc_-012345/hqdefault.jpg",
            "https://ytimg.com.evil.example/x.jpg",
            "not a url",
        ] {
            assert_eq!(external_thumbnail("12345678901234567", url), None, "{url}");
        }
    }

    #[test]
    fn large_image_prefers_canonical_then_valid_stored_then_logo() {
        // valid id + valid stored url -> canonical mqdefault wins.
        assert_eq!(
            video_large_image(
                "12345678901234567",
                Some("https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg"),
                "Abc_-012345",
                true
            ),
            "mp:external/12345678901234567/https%3A%2F%2Fi.ytimg.com%2Fvi%2FAbc_-012345%2Fmqdefault.jpg"
        );
        // invalid id + valid stored ytimg url -> stored url.
        assert_eq!(
            video_large_image(
                "12345678901234567",
                Some("https://i.ytimg.com/vi/Abc_-012345/hqdefault.jpg?x=1"),
                "short",
                true
            ),
            "mp:external/12345678901234567/https%3A%2F%2Fi.ytimg.com%2Fvi%2FAbc_-012345%2Fhqdefault.jpg"
        );
        // invalid id + non-ytimg stored url -> logo (falls through).
        assert_eq!(
            video_large_image(
                "12345678901234567",
                Some("https://example.com/x.jpg"),
                "Abc_-012345",
                true
            ),
            "mp:external/12345678901234567/https%3A%2F%2Fi.ytimg.com%2Fvi%2FAbc_-012345%2Fmqdefault.jpg"
        );
        assert_eq!(
            video_large_image("12345678901234567", None, "short", true),
            LOGO_LIGHT_KEY
        );
        assert_eq!(
            video_large_image("12345678901234567", None, "short", false),
            LOGO_DARK_KEY
        );
    }

    #[test]
    fn logo_keys_follow_theme() {
        assert_eq!(logo_key(true), "logo_light");
        assert_eq!(logo_key(false), "logo_dark");
    }

    #[test]
    fn dots_cycle_zero_to_three_each_four_seconds() {
        assert_eq!(animated_dots(0), "");
        assert_eq!(animated_dots(3_999), "");
        assert_eq!(animated_dots(4_000), ".");
        assert_eq!(animated_dots(8_000), "..");
        assert_eq!(animated_dots(12_000), "...");
        assert_eq!(animated_dots(16_000), "");
    }

    #[test]
    fn priority_change_classifies_identity_vs_cosmetic() {
        fn main_activity(state: &str) -> Activity {
            Activity {
                activity_type: ACTIVITY_TYPE_PLAYING,
                details: Some("Exploring their feed".into()),
                state: Some(state.into()),
                timestamps: Some(Timestamps {
                    start: Some(1_000),
                    end: None,
                }),
                assets: Some(Assets {
                    large_image: Some(LOGO_LIGHT_KEY.into()),
                    large_text: Some("Feedless".into()),
                    small_image: None,
                    small_text: None,
                }),
                instance: false,
            }
        }
        let prev = Some(Some(main_activity("Scrolling")));
        // dots-only change is cosmetic.
        assert!(!priority_change(
            &prev,
            &Some(main_activity("Scrolling..."))
        ));
        // identical is not priority.
        assert!(!priority_change(&prev, &Some(main_activity("Scrolling"))));
        // timestamps-only (values) change is cosmetic.
        let mut moved = main_activity("Scrolling");
        moved.timestamps = Some(Timestamps {
            start: Some(9_999),
            end: Some(19_999),
        });
        assert!(!priority_change(&prev, &Some(moved)));
        // type change is priority.
        let mut watching = main_activity("Scrolling");
        watching.activity_type = ACTIVITY_TYPE_WATCHING;
        assert!(priority_change(&prev, &Some(watching)));
        // details change is priority.
        let mut titled = main_activity("Scrolling");
        titled.details = Some("A title".into());
        assert!(priority_change(&prev, &Some(titled)));
        // state base change (not dots) is priority.
        assert!(priority_change(&prev, &Some(main_activity("In settings"))));
        // assets change (theme logo swap) is priority.
        let mut themed = main_activity("Scrolling");
        themed.assets.as_mut().unwrap().large_image = Some(LOGO_DARK_KEY.into());
        assert!(priority_change(&prev, &Some(themed)));
        // timestamps presence change is priority.
        let mut bare = main_activity("Scrolling");
        bare.timestamps = None;
        assert!(priority_change(&prev, &Some(bare)));
        // None transitions are priority; None->None is not.
        assert!(priority_change(&prev, &None));
        assert!(priority_change(
            &Some(None),
            &Some(main_activity("Scrolling"))
        ));
        assert!(!priority_change(&Some(None), &None));
        // nothing sent yet is priority.
        assert!(priority_change(&None, &Some(main_activity("Scrolling"))));
        assert!(priority_change(&None, &None));
    }

    #[test]
    fn main_activity_precedence_sleeping_then_settings_then_scrolling() {
        let mut snap = snapshot();
        snap.settings_visible = true;
        assert_eq!(
            build_activity(&snap).state.as_deref(),
            Some("In settings..")
        );
        snap.sleeping = true;
        let activity = build_activity(&snap);
        assert_eq!(activity.state.as_deref(), Some("Sleeping.."));
        assert_eq!(activity.activity_type, ACTIVITY_TYPE_PLAYING);
        assert_eq!(activity.details.as_deref(), Some("Exploring their feed"));
        assert_eq!(activity.timestamps.as_ref().unwrap().start, Some(2_000));
        assert_eq!(activity.timestamps.as_ref().unwrap().end, None);
        assert_eq!(
            activity.assets.as_ref().unwrap().small_image.as_deref(),
            Some(SLEEPING_KEY)
        );
        assert_eq!(
            activity.assets.as_ref().unwrap().small_text.as_deref(),
            Some("Idle")
        );
        snap.sleeping = false;
        snap.settings_visible = false;
        let activity = build_activity(&snap);
        assert_eq!(activity.state.as_deref(), Some("Scrolling.."));
        assert_eq!(activity.assets.as_ref().unwrap().small_image, None);
    }

    #[test]
    fn reader_classifies_dispatch_ready_ping_and_close() {
        let ready = AtomicBool::new(false);
        // Discord sends cmd:"DISPATCH", evt:"READY" (not cmd:"READY").
        assert_eq!(
            classify_frame(
                OP_FRAME,
                br#"{"cmd":"DISPATCH","evt":"READY","data":{}}"#,
                &ready
            ),
            FrameAction::None
        );
        assert!(ready.load(Ordering::Relaxed));
        // a bare cmd:READY is not Discord's shape and must not ready us:
        // use a fresh flag to prove only DISPATCH+evt qualifies.
        let ready_bare = AtomicBool::new(false);
        let _ = classify_frame(OP_FRAME, br#"{"cmd":"READY"}"#, &ready_bare);
        assert!(!ready_bare.load(Ordering::Relaxed));
        let ready_wrong_evt = AtomicBool::new(false);
        let _ = classify_frame(
            OP_FRAME,
            br#"{"cmd":"DISPATCH","evt":"ERROR"}"#,
            &ready_wrong_evt,
        );
        assert!(!ready_wrong_evt.load(Ordering::Relaxed));
        assert_eq!(
            classify_frame(OP_PING, b"ping-bytes", &ready),
            FrameAction::Pong
        );
        assert_eq!(classify_frame(OP_CLOSE, b"{}", &ready), FrameAction::Close);
        assert_eq!(classify_frame(99, b"{}", &ready), FrameAction::None);
    }

    #[test]
    fn sleeping_after_afk_window() {
        let start = Instant::now();
        assert!(!is_sleeping(None, start));
        assert!(!is_sleeping(Some(start), start + Duration::from_secs(299)));
        assert!(is_sleeping(Some(start), start + Duration::from_secs(300)));
    }
}
