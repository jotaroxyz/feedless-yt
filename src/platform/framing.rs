use std::{
    io::{self, Read, Write},
    thread,
    time::Duration,
};

/// decision returned before each read attempt in `read_exact`.
pub(crate) enum PollStep {
    /// attempt the read now.
    Ready,
    /// wait, then re-run the wait closure without reading.
    Retry(Duration),
}

/// fill `buf` exactly, calling `wait` before every read attempt.
/// `wait` errors propagate; `WouldBlock`/`TimedOut` reads sleep
/// `retry_delay` and retry, `Interrupted` reads retry immediately.
pub(crate) fn read_exact<R: Read>(
    reader: &mut R,
    mut buf: &mut [u8],
    retry_delay: Duration,
    mut wait: impl FnMut(&mut R) -> io::Result<PollStep>,
) -> io::Result<()> {
    while !buf.is_empty() {
        match wait(reader)? {
            PollStep::Ready => {}
            PollStep::Retry(delay) => {
                thread::sleep(delay);
                continue;
            }
        }
        match reader.read(buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => buf = &mut buf[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                thread::sleep(retry_delay)
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// write all `parts` in order, calling `check` before every write attempt;
/// does not flush. `WouldBlock`/`TimedOut` writes sleep `retry_delay` and
/// retry, `Interrupted` writes retry immediately.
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
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    thread::sleep(retry_delay)
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}
