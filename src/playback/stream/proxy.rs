use std::{
    io::{self, Cursor, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{anyhow, Result};
use reqwest::{header::HeaderMap, Client};
use tiny_http::{HTTPVersion, Header, Response, StatusCode};

use crate::platform::private::random_token;

use super::tracks::{allowed_url, default_quality_index, Stream, VideoTrack};
use super::{
    check_cancel, header_token, PlaybackOptions, FORBIDDEN_RETRY_DELAY, HEADER_LIMIT, WORKERS,
};

pub(super) struct State {
    pub(super) listener: TcpListener,
    pub(super) host: String,
    pub(super) token: String,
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

pub(super) struct Server {
    pub(super) state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    pub(super) fn new(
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

    pub(super) fn shutdown(&mut self) {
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

pub(super) struct Request {
    pub(super) path: String,
    pub(super) head: bool,
    pub(super) range: Option<String>,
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

pub(super) fn parse_request(bytes: &[u8], host: &str) -> std::result::Result<Request, u16> {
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

pub(super) fn valid_range(value: &str) -> bool {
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
            include_str!("../player.html").as_bytes(),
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

pub(super) fn upstream_headers(
    status: u16,
    source: &HeaderMap,
) -> Option<(Vec<Header>, Option<usize>)> {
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

pub(super) struct CancelReader<'a> {
    pub(super) response: reqwest::Response,
    pub(super) state: &'a State,
    pub(super) remaining: Option<u64>,
    pub(super) chunk: Cursor<Vec<u8>>,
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
    pub(super) state: &'a State,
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
