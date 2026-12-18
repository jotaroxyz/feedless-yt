use std::{
    io::{self, Cursor, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use reqwest::{
    header::{HeaderMap, HeaderValue},
    Client,
};
use tiny_http::{HTTPVersion, Response, StatusCode};
use url::Url;

use super::super::tracks::{Stream, VideoTrack};
use super::policy::{parse_request, upstream_headers, upstream_range, valid_range, RANGE_CHUNK};
use super::relay::CancelReader;
use super::server::Server;
use crate::playback::stream::{MediaOptions, WORKERS};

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
        MediaOptions {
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
fn upstream_ranges_are_always_bounded_and_preserve_explicit_ranges() {
    assert_eq!(upstream_range(None), format!("bytes=0-{}", RANGE_CHUNK - 1));
    assert_eq!(
        upstream_range(Some("bytes=0-")),
        format!("bytes=0-{}", RANGE_CHUNK - 1)
    );
    assert_eq!(
        upstream_range(Some("bytes=5-")),
        format!("bytes=5-{}", 5 + RANGE_CHUNK - 1)
    );
    assert_eq!(upstream_range(Some("bytes=5-100")), "bytes=5-100");
    assert_eq!(upstream_range(Some("bytes=-20")), "bytes=-20");
    assert_eq!(
        upstream_range(Some(&format!("bytes={}-", u64::MAX))),
        format!("bytes={0}-{0}", u64::MAX)
    );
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
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nContent-Type: video/webm\r\n\r\n0",
                )
                .unwrap();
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
fn proxy_drops_upstream_responses_without_killing_workers() {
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
        MediaOptions {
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
