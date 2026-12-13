use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use crate::platform::logging;

use super::{
    framing::{invalid_frame, read_file, read_frame, tick, write_frame},
    protocol::{
        netscape, now, BridgeResult, Descriptor, Failure, Reply, Request, COOKIE_TIMEOUT,
        DESCRIPTOR_LIMIT, MESSAGE_LIMIT, POLL, REQUEST_LIMIT,
    },
};

#[cfg(windows)]
pub(crate) fn snapshot_result(cancel: &AtomicBool) -> BridgeResult<Vec<u8>> {
    if cancel.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    let directory = super::discovery::connector_directory().map_err(|_| Failure::Disconnected)?;
    logging::debug("asking the browser connector for fresh cookies");
    let result = snapshot_from(&directory.join("connection.json"), cancel);
    match &result {
        Ok(_) => logging::debug("received fresh browser connector cookies"),
        Err(failure) => logging::debug(format!(
            "browser connector cookie request failed: {failure:?}"
        )),
    }
    result
}

pub(super) fn snapshot_from(path: &Path, cancel: &AtomicBool) -> BridgeResult<Vec<u8>> {
    let deadline = Instant::now() + COOKIE_TIMEOUT + Duration::from_secs(5);
    tick(cancel, deadline).map_err(|_| Failure::Cancelled)?;
    let bytes = read_file(path, DESCRIPTOR_LIMIT).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            Failure::InvalidResponse
        } else {
            Failure::Disconnected
        }
    })?;
    let descriptor: Descriptor =
        serde_json::from_slice(&bytes).map_err(|_| Failure::InvalidResponse)?;
    if descriptor.version != 1
        || descriptor.port == 0
        || descriptor.token.len() != 40
        || !descriptor.token.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(Failure::InvalidResponse);
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, descriptor.port));
    logging::debug("connecting to the browser connector");
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|_| Failure::Disconnected)?;
    let response = (|| -> io::Result<Reply> {
        socket.set_read_timeout(Some(POLL))?;
        socket.set_write_timeout(Some(POLL))?;
        write_frame(
            &mut socket,
            &Request {
                token: descriptor.token,
            },
            REQUEST_LIMIT,
            || tick(cancel, deadline),
        )?;
        let bytes = read_frame(&mut socket, MESSAGE_LIMIT, || tick(cancel, deadline))?;
        serde_json::from_slice(&bytes).map_err(|_| invalid_frame())
    })();
    if cancel.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(Failure::Timeout);
    }
    match response.map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            Failure::InvalidResponse
        } else {
            Failure::Disconnected
        }
    })? {
        Reply::Cookies { cookies } => netscape(&cookies, now()),
        Reply::Error { code } => {
            logging::debug(format!(
                "the browser connector refused cookies with {code:?}"
            ));
            Err(code)
        }
    }
}
