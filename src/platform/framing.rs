use std::{
    io::{self, Read, Write},
    thread,
    time::Duration,
};

pub(crate) enum PollStep {
    Ready,
    Retry(Duration),
}

fn retryable(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

pub(crate) fn read_exact<R: Read>(
    reader: &mut R,
    mut buf: &mut [u8],
    retry_delay: Duration,
    mut wait: impl FnMut(&mut R) -> io::Result<PollStep>,
) -> io::Result<()> {
    while !buf.is_empty() {
        if let PollStep::Retry(delay) = wait(reader)? {
            thread::sleep(delay);
            continue;
        }
        match reader.read(buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => buf = &mut buf[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if retryable(error.kind()) => thread::sleep(retry_delay),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn write_exact<W: Write>(
    writer: &mut W,
    parts: &[&[u8]],
    retry_delay: Duration,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    for part in parts {
        let mut part = *part;
        while !part.is_empty() {
            check()?;
            match writer.write(part) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => part = &part[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if retryable(error.kind()) => thread::sleep(retry_delay),
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}
