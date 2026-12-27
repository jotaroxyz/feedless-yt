use std::{
    future::Future,
    io::{self, Cursor, Read, Write},
    net::TcpStream,
    time::Duration,
};

use tiny_http::{HTTPVersion, Response, StatusCode};

use super::super::tracks::{allowed_url, Stream, Subtitle};
use super::super::SUBTITLE_LIMIT;
use super::policy::{
    header, local_reply, send_upstream, send_upstream_forbidden_retry, upstream_headers, Request,
};
use super::server::State;
use crate::platform::{logging, net};

pub(super) fn proxy(
    socket: &mut TcpStream,
    state: &State,
    stream: &Stream,
    request: &Request,
) -> io::Result<()> {
    if state.stopped() {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    let response = send_upstream(state, stream, request)
        .map_err(|_| ())
        .and_then(|response| {
            send_upstream_forbidden_retry(state, stream, request, response).map_err(|_| ())
        });
    let Ok(response) = response else {
        local_reply(
            socket,
            502,
            "text/plain",
            b"Playback upstream unavailable; retry playback",
            request.head,
        );
        return Ok(());
    };
    if !allowed_url(response.url()) || !matches!(response.status().as_u16(), 200 | 206 | 416) {
        logging::warn(format!(
            "playback upstream rejected stage=response status={} url_allowed={}",
            response.status().as_u16(),
            allowed_url(response.url())
        ));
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
        Ok(result) => result,
        Err(reason) => {
            logging::warn(format!(
                "playback upstream rejected stage=headers reason={reason} status={status}"
            ));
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
                            logging::debug(format!(
                                "playback upstream stream failed {}",
                                net::error_detail(&error)
                            ));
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

enum SubtitleFailure {
    Cancelled,
    Failed,
}

async fn await_or_stop<T>(state: &State, future: impl Future<Output = T>) -> Option<T> {
    tokio::pin!(future);
    loop {
        if state.stopped() {
            return None;
        }
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(25), &mut future).await {
            return Some(result);
        }
    }
}

async fn fetch_subtitle(state: &State, subtitle: &Subtitle) -> Result<Vec<u8>, SubtitleFailure> {
    let response = await_or_stop(
        state,
        state.subtitle_client.get(subtitle.url.clone()).send(),
    )
    .await
    .ok_or(SubtitleFailure::Cancelled)?
    .map_err(|error| {
        logging::debug(format!(
            "playback subtitle upstream request failed {}",
            net::error_detail(&error)
        ));
        SubtitleFailure::Failed
    })?;
    if response.status() != reqwest::StatusCode::OK {
        logging::warn(format!(
            "playback subtitle upstream rejected stage=status status={}",
            response.status().as_u16()
        ));
        return Err(SubtitleFailure::Failed);
    }
    if response
        .content_length()
        .is_some_and(|length| length > SUBTITLE_LIMIT as u64)
    {
        logging::warn(format!(
            "playback subtitle upstream rejected stage=size length={} limit={SUBTITLE_LIMIT}",
            response.content_length().unwrap_or(0)
        ));
        return Err(SubtitleFailure::Failed);
    }
    let mut response = response;
    let mut body = Vec::new();
    loop {
        let chunk = await_or_stop(state, response.chunk())
            .await
            .ok_or(SubtitleFailure::Cancelled)?;
        match chunk {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > SUBTITLE_LIMIT {
                    logging::warn(format!(
                        "playback subtitle upstream rejected stage=size bytes={} limit={SUBTITLE_LIMIT}",
                        body.len().saturating_add(chunk.len())
                    ));
                    return Err(SubtitleFailure::Failed);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => {
                logging::debug(format!(
                    "playback subtitle upstream stream failed {}",
                    net::error_detail(&error)
                ));
                return Err(SubtitleFailure::Failed);
            }
        }
    }
    Ok(normalize_vtt(&body))
}

fn cue_timestamp(value: &[u8]) -> bool {
    !value.is_empty()
        && value.contains(&b':')
        && value.contains(&b'.')
        && value
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b':' || *byte == b'.')
}

fn write_cue_timing(output: &mut Vec<u8>, line: &[u8]) -> bool {
    let Some(arrow) = line.windows(3).position(|window| window == b"-->") else {
        return false;
    };
    let start = line[..arrow].trim_ascii();
    let end = line[arrow + 3..].trim_ascii_start();
    let end_len = end
        .iter()
        .position(|byte| byte.is_ascii_whitespace())
        .unwrap_or(end.len());
    let end = &end[..end_len];
    if !cue_timestamp(start) || !cue_timestamp(end) {
        return false;
    }
    output.extend_from_slice(start);
    output.extend_from_slice(b" --> ");
    output.extend_from_slice(end);
    true
}

fn normalize_vtt(body: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(body.len());
    for line in body.split_inclusive(|byte| *byte == b'\n') {
        let (content, ending) = if let Some(content) = line.strip_suffix(b"\r\n") {
            (content, &b"\r\n"[..])
        } else if let Some(content) = line.strip_suffix(b"\n") {
            (content, &b"\n"[..])
        } else {
            (line, &b""[..])
        };
        if !write_cue_timing(&mut output, content) {
            output.extend_from_slice(line);
            continue;
        }
        output.extend_from_slice(ending);
    }
    output
}

pub(super) fn proxy_subtitle(
    socket: &mut TcpStream,
    state: &State,
    subtitle: &Subtitle,
    request: &Request,
) -> io::Result<()> {
    if state.stopped() {
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    match state.runtime.block_on(fetch_subtitle(state, subtitle)) {
        Ok(body) => {
            local_reply(socket, 200, "text/vtt; charset=utf-8", &body, request.head);
            Ok(())
        }
        Err(SubtitleFailure::Cancelled) => Err(io::ErrorKind::ConnectionAborted.into()),
        Err(SubtitleFailure::Failed) => {
            local_reply(
                socket,
                502,
                "text/plain",
                b"Playback subtitles unavailable",
                request.head,
            );
            Ok(())
        }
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
    use super::normalize_vtt;

    #[test]
    fn vtt_cues_drop_placement_settings_and_keep_other_lines() {
        assert_eq!(
            normalize_vtt(
                b"WEBVTT\r\n\r\n00:00:01.000 --> 00:00:02.500 align:start position:0%\r\nhello --> world\r\n00:01.000 --> 00:02.000 line:90%"
            ),
            b"WEBVTT\r\n\r\n00:00:01.000 --> 00:00:02.500\r\nhello --> world\r\n00:01.000 --> 00:02.000"
        );
    }
}
