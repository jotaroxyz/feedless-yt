use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::{net::Ipv4Addr, path::Path};

use anyhow::{anyhow, bail, Result};

#[cfg(windows)]
use crate::platform::private::random_token;

#[cfg(windows)]
use super::{
    discovery::{connector_directory, Discovery},
    install::install,
    protocol::{Descriptor, ORIGIN},
};

use super::{
    framing::{read_frame, tick, write_frame},
    protocol::{
        netscape, now, BridgeResult, BrowserCookie, Failure, NativeError, NativeMessage,
        NativeRequest, Reply, Request, COOKIE_TIMEOUT, MESSAGE_LIMIT, POLL, REQUEST_LIMIT,
    },
};

pub(super) struct NativePort {
    pub(super) incoming: Receiver<NativeMessage>,
    pub(super) outgoing: SyncSender<(u64, SyncSender<bool>)>,
    pub(super) stopped: Arc<AtomicBool>,
}

impl NativePort {
    pub(super) fn new(
        input: impl Read + Send + 'static,
        output: impl Write + Send + 'static,
    ) -> Result<Self> {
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

    pub(super) fn hello(&self) -> BridgeResult<()> {
        match self.incoming.recv_timeout(Duration::from_secs(10)) {
            Ok(NativeMessage::Hello { version: 1 }) => Ok(()),
            _ => Err(Failure::InvalidResponse),
        }
    }

    pub(super) fn cookies(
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

    pub(super) fn check(&self, socket: &TcpStream, deadline: Instant) -> BridgeResult<()> {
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

pub(super) fn serve(listener: TcpListener, port: &NativePort, token: &str) -> Result<()> {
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
pub(super) fn single_host(directory: &Path) -> Result<std::os::windows::io::OwnedHandle> {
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
    // the native host never logs or renders text; this is its stderr only.
    port.hello()
        .map_err(|failure| anyhow!("Browser connector handshake failed: {failure:?}"))?;
    let directory = connector_directory().map_err(|error| anyhow!("{error:?}"))?;
    let _single_host = single_host(&directory)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| anyhow!("Cannot start the private browser connector listener"))?;
    let descriptor = Descriptor {
        version: 1,
        port: listener.local_addr()?.port(),
        token: random_token(),
    };
    let _discovery = Discovery::publish(&directory, &descriptor, &port.stopped)
        .map_err(|error| anyhow!("{error:?}"))?;
    serve(listener, &port, &descriptor.token)
}

#[cfg(windows)]
pub(crate) fn startup() -> Option<Result<()>> {
    let argument = std::env::args_os().nth(1)?;
    if argument == "--install-cookie-bridge" {
        return Some(
            install(&AtomicBool::new(false))
                .map(|_| ())
                .map_err(|error| anyhow!("{error:?}")),
        );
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
