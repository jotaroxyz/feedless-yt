use std::{
    io::{self, Cursor},
    thread,
    time::{Duration, Instant},
};

use reqwest::header::HeaderMap;
use tiny_http::{HTTPVersion, Header, Response, StatusCode};

use crate::cookies::netscape::header_token;
use crate::platform::logging;

use super::super::tracks::Stream;
use super::super::{FORBIDDEN_RETRY_DELAY, HEADER_LIMIT};
use super::server::State;

pub(super) const RANGE_CHUNK: u64 = 10 * 1024 * 1024;

pub(super) struct Request {
    pub(super) path: String,
    pub(super) head: bool,
    pub(super) range: Option<String>,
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

pub(super) fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("validated HTTP header")
}

pub(super) fn local_reply(
    socket: &mut std::net::TcpStream,
    status: u16,
    mime: &str,
    body: &[u8],
    head: bool,
) {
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

pub(super) fn upstream_range(range: Option<&str>) -> String {
    let Some(range) = range else {
        return format!("bytes=0-{}", RANGE_CHUNK - 1);
    };
    let Some((start, end)) = range
        .strip_prefix("bytes=")
        .and_then(|range| range.split_once('-'))
    else {
        return range.to_owned();
    };
    if start.is_empty() || !end.is_empty() {
        return range.to_owned();
    }
    let Ok(start) = start.parse::<u64>() else {
        return range.to_owned();
    };
    format!("bytes={start}-{}", start.saturating_add(RANGE_CHUNK - 1))
}

fn upstream_request(state: &State, stream: &Stream, request: &Request) -> reqwest::RequestBuilder {
    (if request.head {
        state.client.head(stream.url.clone())
    } else {
        state.client.get(stream.url.clone())
    })
    .headers(stream.headers.clone())
    .header(
        reqwest::header::RANGE,
        upstream_range(request.range.as_deref()),
    )
}

pub(super) fn request_failure_kind(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_redirect() {
        "redirect"
    } else if error.is_decode() {
        "decode"
    } else if error.is_body() {
        "body"
    } else {
        "request"
    }
}

pub(super) fn send_upstream(
    state: &State,
    stream: &Stream,
    request: &Request,
) -> std::result::Result<reqwest::Response, reqwest::Error> {
    let response = state
        .runtime
        .block_on(upstream_request(state, stream, request).send());
    if let Err(error) = &response {
        logging::debug(format!(
            "playback upstream request failed: {}",
            request_failure_kind(error)
        ));
    }
    response
}

pub(super) fn send_upstream_forbidden_retry(
    state: &State,
    stream: &Stream,
    request: &Request,
    response: reqwest::Response,
) -> io::Result<reqwest::Response> {
    let as_io = |error: reqwest::Error| io::Error::other(error.to_string());
    if response.status() != reqwest::StatusCode::FORBIDDEN {
        return Ok(response);
    }
    logging::debug("playback upstream returned 403; retrying immediately");
    drop(response);
    let response = send_upstream(state, stream, request).map_err(as_io)?;
    if response.status() != reqwest::StatusCode::FORBIDDEN {
        return Ok(response);
    }
    logging::debug("playback upstream returned 403; retrying after cooldown");
    drop(response);
    wait_for_forbidden_retry(state)?;
    let response = send_upstream(state, stream, request).map_err(as_io)?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        logging::debug("playback upstream returned 403 after retries");
    }
    Ok(response)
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
