use std::{
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use super::activity::Activity;

pub(super) const OP_HANDSHAKE: u32 = 0;
pub(super) const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const MAX_PAYLOAD: usize = 1_000_000;

pub(crate) fn encode_frame(opcode: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

pub(super) fn write_frame(
    stream: &mut impl Write,
    opcode: u32,
    payload: &[u8],
) -> std::io::Result<()> {
    crate::platform::framing::write_exact(
        stream,
        &[&encode_frame(opcode, payload)],
        Duration::from_millis(20),
        || Ok(()),
    )?;
    stream.flush()
}

pub(super) fn handshake_json(client_id: &str) -> String {
    serde_json::json!({ "v": 1, "client_id": client_id }).to_string()
}

pub(super) fn set_activity_json(pid: u32, activity: Option<&Activity>, nonce: u64) -> String {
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
pub(super) type PipeStream = std::fs::File;
#[cfg(unix)]
pub(super) type PipeStream = std::os::unix::net::UnixStream;

#[cfg(windows)]
pub(super) fn connect_pipe(index: u32) -> std::io::Result<PipeStream> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!(r"\\.\pipe\discord-ipc-{index}"))
}

#[cfg(unix)]
pub(super) fn connect_pipe(index: u32) -> std::io::Result<PipeStream> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("TMPDIR").filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "/tmp".into());
    let path = std::path::Path::new(&base).join(format!("discord-ipc-{index}"));
    PipeStream::connect(path)
}

#[cfg(not(any(windows, unix)))]
pub(super) fn connect_pipe(_index: u32) -> std::io::Result<PipeStream> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}

#[cfg(windows)]
pub(super) fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    stream.try_clone()
}

#[cfg(unix)]
pub(super) fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    stream.try_clone()
}

#[cfg(not(any(windows, unix)))]
pub(super) fn clone_stream(stream: &PipeStream) -> std::io::Result<PipeStream> {
    let _ = stream;
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}

pub(super) struct Connection {
    pub(super) writer: Arc<Mutex<PipeStream>>,
    pub(super) ready: Arc<AtomicBool>,
    pub(super) dead: Arc<AtomicBool>,
    pub(super) cancel: Arc<AtomicBool>,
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
    let wait = |reader: &mut PipeStream| -> io::Result<crate::platform::framing::PollStep> {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        #[cfg(windows)]
        {
            match pipe_poll(reader) {
                Poll::Data => Ok(crate::platform::framing::PollStep::Ready),
                Poll::Empty => Ok(crate::platform::framing::PollStep::Retry(
                    Duration::from_millis(20),
                )),
                Poll::Gone => Err(io::ErrorKind::UnexpectedEof.into()),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = reader;
            Ok(crate::platform::framing::PollStep::Ready)
        }
    };
    crate::platform::framing::read_exact(reader, buf, Duration::from_millis(20), wait).is_ok()
}

pub(super) fn spawn_reader(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::presence::{build_activity, Snapshot, VideoSnap};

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

        let mut snap = Snapshot {
            dark: true,
            now_ms: 10_000,
            video: Some(VideoSnap {
                title: "A title".into(),
                channel: "A channel".into(),
                anchor: None,
                opened_ms: 1_000,
                duration_secs: Some(100),
            }),
            settings_visible: false,
            sleeping: false,
            main_since_ms: 2_000,
        };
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
}
