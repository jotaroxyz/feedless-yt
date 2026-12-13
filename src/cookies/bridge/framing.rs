use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::platform::framing;

const RETRY_DELAY: Duration = Duration::from_millis(5);

pub(super) fn invalid_frame() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid browser connector message",
    )
}

pub(super) fn read_frame(
    reader: &mut impl Read,
    limit: usize,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    framing::read_exact(reader, &mut header, RETRY_DELAY, |_| {
        check().map(|()| framing::PollStep::Ready)
    })?;
    let length = u32::from_ne_bytes(header) as usize;
    if length == 0 || length > limit {
        return Err(invalid_frame());
    }
    let mut bytes = vec![0; length];
    framing::read_exact(reader, &mut bytes, RETRY_DELAY, |_| {
        check().map(|()| framing::PollStep::Ready)
    })?;
    Ok(bytes)
}

pub(super) fn write_frame(
    writer: &mut impl Write,
    value: &impl Serialize,
    limit: usize,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| invalid_frame())?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err(invalid_frame());
    }
    framing::write_exact(
        writer,
        &[&(bytes.len() as u32).to_ne_bytes(), &bytes],
        RETRY_DELAY,
        &mut check,
    )?;
    check()?;
    writer.flush()
}

pub(super) fn tick(cancel: &AtomicBool, deadline: Instant) -> io::Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(io::ErrorKind::Interrupted.into())
    } else if Instant::now() >= deadline {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Ok(())
    }
}

pub(super) fn read_file(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(invalid_frame());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid_frame());
    }
    Ok(bytes)
}
