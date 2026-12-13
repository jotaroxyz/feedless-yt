use std::{
    io::{self, Read},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use reqwest::Client;

use crate::platform::private::random_token;

use super::super::tracks::{default_quality_index, Stream, VideoTrack};
use super::super::{check_cancel, PlaybackError, PlaybackOptions, HEADER_LIMIT, WORKERS};
use super::policy::{local_reply, parse_request, Request};
use super::relay::proxy;

pub(crate) struct State {
    pub(super) listener: TcpListener,
    pub(crate) host: String,
    pub(crate) token: String,
    pub(super) client: Client,
    pub(super) runtime: tokio::runtime::Runtime,
    pub(super) videos: Vec<VideoTrack>,
    pub(super) audio: Option<Stream>,
    pub(super) start_seconds: u64,
    pub(super) background: String,
    pub(super) volume_percent: u8,
    pub(super) default_quality: usize,
    pub(super) stop: AtomicBool,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) sockets: Mutex<Vec<Option<TcpStream>>>,
}

impl State {
    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire)
    }

    pub(super) fn close_sockets(&self) {
        if let Ok(sockets) = self.sockets.lock() {
            for socket in sockets.iter().flatten() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

pub(crate) struct Server {
    pub(crate) state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    pub(crate) fn new(
        client: Client,
        videos: Vec<VideoTrack>,
        audio: Option<Stream>,
        start_seconds: u64,
        background: String,
        options: PlaybackOptions,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, PlaybackError> {
        check_cancel(&cancel)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| PlaybackError::ServerRuntime)?;
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| PlaybackError::ServerBind)?;
        listener
            .set_nonblocking(true)
            .map_err(|_| PlaybackError::ServerConfigure)?;
        let host = listener
            .local_addr()
            .map_err(|_| PlaybackError::ServerAddress)?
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
                    .map_err(|_| PlaybackError::ServerWorker)?,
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
                .map_err(|_| PlaybackError::ServerCancellation)?,
        );
        Ok(server)
    }

    pub(crate) fn shutdown(&mut self) {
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
            include_str!("../../player.html").as_bytes(),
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
