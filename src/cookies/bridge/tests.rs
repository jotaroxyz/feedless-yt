use std::{
    fs,
    io::{self, Cursor, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::path::Path;

use anyhow::Result;
use serde::Serialize;
use serde_json::json;

use crate::platform::private::random_token;

use super::client::snapshot_from;
use super::discovery::Discovery;
use super::framing::{read_file, read_frame, tick, write_frame};
#[cfg(windows)]
use super::host::single_host;
use super::host::{serve, NativePort};
use super::probe::{connector_browser_images, tasklist_has_connector_browser, tasklist_has_image};
use super::protocol::{
    netscape, BridgeResult, BrowserCookie, Descriptor, Failure, NativeMessage, COOKIE_COUNT_LIMIT,
    DESCRIPTOR_LIMIT, MESSAGE_LIMIT, POLL,
};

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
fn connector_images_cover_edge_chrome_and_brave_only() {
    assert_eq!(
        connector_browser_images(),
        ["chrome.exe", "msedge.exe", "brave.exe"]
    );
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
fn tasklist_csv_output_detects_any_connector_browser() {
    let output = "\"firefox.exe\",\"1234\",\"Console\",\"1\",\"1,234 K\"\r\n\"svchost.exe\",\"1\",\"Services\",\"0\",\"1 K\"\r\n";
    assert!(!tasklist_has_connector_browser(output));
    for image in connector_browser_images() {
        let running = format!("{output}\"{image}\",\"2\",\"Console\",\"1\",\"1 K\"\r\n");
        assert!(tasklist_has_connector_browser(&running), "missed {image}");
    }
    assert!(!tasklist_has_connector_browser(
        "INFO: No tasks are running which match the specified criteria.\r\n"
    ));
    assert!(!tasklist_has_connector_browser(""));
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
    let discovery = Discovery::publish(&directory, &descriptor, &AtomicBool::new(false)).unwrap();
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
        unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) },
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
