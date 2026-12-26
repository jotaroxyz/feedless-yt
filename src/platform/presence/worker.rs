use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use super::activity::{priority_change, Activity};
use super::ipc::{
    clone_stream, connect_pipe, handshake_json, set_activity_json, spawn_reader, write_frame,
    Connection, PipeStream, OP_FRAME, OP_HANDSHAKE,
};

fn drain_latest(rx: &Receiver<Option<Activity>>, desired: &mut Option<Activity>) -> bool {
    let mut updated = false;
    while let Ok(value) = rx.try_recv() {
        *desired = value;
        updated = true;
    }
    updated
}

pub(crate) struct Handle {
    tx: Sender<Option<Activity>>,
}

impl Handle {
    pub(crate) fn new(client_id: String) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("presence-worker".into())
            .spawn(move || run_worker(rx, client_id))
            .map_err(|error| {
                crate::platform::logging::error(format!(
                    "presence worker spawn failed {}",
                    crate::platform::logging::io_error(&error)
                ));
            })
            .ok();
        Self { tx }
    }

    pub(crate) fn set(&self, activity: Option<Activity>) {
        let _ = self.tx.send(activity);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(None);
    }
}

fn run_worker(rx: Receiver<Option<Activity>>, client_id: String) {
    let pid = std::process::id();
    let mut desired: Option<Activity> = None;
    let mut dirty = false;
    let mut connection: Option<Connection> = None;
    let mut sent: Option<Option<Activity>> = None;
    let mut last_send: Option<Instant> = None;
    let mut nonce: u64 = 1;
    let mut backoff_ms: u64 = 250;
    let mut next_attempt = Instant::now();
    let mut failure_logged = false;

    loop {
        match rx.recv_timeout(Duration::from_millis(15)) {
            Ok(value) => {
                desired = value;
                dirty = true;
                drain_latest(&rx, &mut desired);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(conn) = &connection {
                    if conn.ready.load(Ordering::Relaxed) && !conn.dead.load(Ordering::Relaxed) {
                        if let Ok(mut stream) = conn.writer.lock() {
                            let _ = write_frame(
                                &mut *stream,
                                OP_FRAME,
                                set_activity_json(pid, None, nonce).as_bytes(),
                            );
                        }
                    }
                    conn.cancel.store(true, Ordering::Relaxed);
                }
                break;
            }
        }

        if connection
            .as_ref()
            .is_some_and(|conn| conn.dead.load(Ordering::Relaxed))
        {
            if let Some(old) = connection.take() {
                old.cancel.store(true, Ordering::Relaxed);
            }
            sent = None;
            next_attempt = Instant::now() + Duration::from_millis(backoff_ms);
            backoff_ms = (backoff_ms * 2).min(30_000);
        }

        if connection.is_none() && Instant::now() >= next_attempt {
            match try_connect(&client_id, &rx, &mut desired, &mut dirty) {
                Ok(conn) => {
                    connection = Some(conn);
                    sent = None;
                    backoff_ms = 250;
                    failure_logged = false;
                    crate::platform::logging::debug("presence worker connected");
                }
                Err(reason) => {
                    if !failure_logged {
                        crate::platform::logging::debug(format!(
                            "presence worker connect failed {reason}"
                        ));
                        failure_logged = true;
                    }
                    next_attempt = Instant::now() + Duration::from_millis(backoff_ms);
                    backoff_ms = (backoff_ms * 2).min(30_000);
                }
            }
        }

        let Some(conn) = &connection else {
            continue;
        };
        if !conn.ready.load(Ordering::Relaxed) || conn.dead.load(Ordering::Relaxed) {
            continue;
        }
        if !dirty && sent.as_ref() == Some(&desired) {
            continue;
        }
        let in_cooldown = last_send.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if in_cooldown && !priority_change(&sent, &desired) {
            continue;
        }
        let payload = set_activity_json(pid, desired.as_ref(), nonce);
        nonce += 1;
        let sent_ok = match conn.writer.lock() {
            Ok(mut stream) => match write_frame(&mut *stream, OP_FRAME, payload.as_bytes()) {
                Ok(()) => true,
                Err(error) => {
                    crate::platform::logging::debug(format!(
                        "presence worker failed stage=write {}",
                        crate::platform::logging::io_error(&error)
                    ));
                    false
                }
            },
            Err(_) => {
                crate::platform::logging::debug("presence worker failed stage=writer_lock");
                false
            }
        };
        if sent_ok {
            sent = Some(desired.clone());
            dirty = false;
            last_send = Some(Instant::now());
        } else {
            conn.dead.store(true, Ordering::Relaxed);
        }
    }
    crate::platform::logging::debug("presence worker stopped");
}

fn try_connect(
    client_id: &str,
    rx: &Receiver<Option<Activity>>,
    desired: &mut Option<Activity>,
    dirty: &mut bool,
) -> Result<Connection, String> {
    let mut failure = "stage=connect reason=no_pipe".to_owned();
    for index in 0..10 {
        let stream = match connect_pipe(index) {
            Ok(stream) => stream,
            Err(error) => {
                failure = format!(
                    "stage=connect pipe={index} {}",
                    crate::platform::logging::io_error(&error)
                );
                continue;
            }
        };
        let reader = match clone_stream(&stream) {
            Ok(reader) => reader,
            Err(error) => {
                failure = format!(
                    "stage=clone pipe={index} {}",
                    crate::platform::logging::io_error(&error)
                );
                continue;
            }
        };
        let writer = Arc::new(Mutex::new(stream));
        let ready = Arc::new(AtomicBool::new(false));
        let dead = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        spawn_reader(
            reader,
            writer.clone(),
            ready.clone(),
            dead.clone(),
            cancel.clone(),
        );
        let abort = |writer: &Arc<Mutex<PipeStream>>, dead: &AtomicBool, cancel: &AtomicBool| {
            cancel.store(true, Ordering::Relaxed);
            if let Ok(stream) = writer.lock() {
                #[cfg(unix)]
                let _ = stream.shutdown(std::net::Shutdown::Both);
                #[cfg(not(unix))]
                let _ = &*stream;
            } else {
                dead.store(true, Ordering::Relaxed);
            }
        };
        {
            let Ok(mut stream) = writer.lock() else {
                failure = format!("stage=writer_lock pipe={index}");
                abort(&writer, &dead, &cancel);
                continue;
            };
            if let Err(error) = write_frame(
                &mut *stream,
                OP_HANDSHAKE,
                handshake_json(client_id).as_bytes(),
            ) {
                failure = format!(
                    "stage=handshake_write pipe={index} {}",
                    crate::platform::logging::io_error(&error)
                );
                drop(stream);
                abort(&writer, &dead, &cancel);
                continue;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut succeeded = false;
        loop {
            if ready.load(Ordering::Relaxed) {
                succeeded = true;
                break;
            }
            if dead.load(Ordering::Relaxed) || Instant::now() >= deadline {
                break;
            }
            if drain_latest(rx, desired) {
                *dirty = true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if succeeded {
            return Ok(Connection {
                writer,
                ready,
                dead,
                cancel,
            });
        }
        failure = format!(
            "stage=handshake pipe={index} reason={}",
            if dead.load(Ordering::Relaxed) {
                "closed"
            } else {
                "timeout"
            }
        );
        abort(&writer, &dead, &cancel);
    }
    Err(failure)
}
