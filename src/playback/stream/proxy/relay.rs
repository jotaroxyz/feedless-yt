use std::{
    io::{self, Cursor, Read, Write},
    net::TcpStream,
};

use tiny_http::{HTTPVersion, Response, StatusCode};

use super::super::tracks::{allowed_url, Stream};
use super::policy::{
    header, local_reply, request_failure_kind, send_upstream, send_upstream_forbidden_retry,
    upstream_headers, Request,
};
use super::server::State;
use crate::platform::logging;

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
        logging::debug(format!(
            "playback upstream response rejected: status {} allowed_url={}",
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
        Some(result) => result,
        None => {
            logging::debug(format!(
                "playback upstream headers rejected: status {status}"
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
                                "playback upstream stream failed: {}",
                                request_failure_kind(&error)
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
