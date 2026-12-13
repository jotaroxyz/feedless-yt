//! per-session log files under `<app data>/logs`.
//!
//! `init` creates `<app data>/logs/feedless-yt.exe_DD-MM-YYYY_HH_MM_SS.log` for
//! the current GUI session and deletes log files whose name timestamp is at
//! least seven days old. console mirroring happens only in debug builds and
//! only after `init`, so tests and the cookie native host stay silent.

use chrono::{Duration, Local, NaiveDateTime};
use std::{
    fmt::Display,
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const APP_NAME: &str = "feedless-yt";
const EXE_MARKER: &str = ".exe_";
const SUFFIX: &str = ".log";
const STAMP: &str = "%d-%m-%Y_%H_%M_%S";
const RETENTION_DAYS: i64 = 7;
const LOG_DIRECTORY: &str = "logs";

#[derive(Clone, Copy)]
enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
            Level::Error => "ERROR",
        }
    }

    fn color(self) -> &'static str {
        match self {
            Level::Debug => "\x1b[35m",
            Level::Info => "\x1b[32m",
            Level::Warn => "\x1b[33m",
            Level::Error => "\x1b[31m",
        }
    }
}

struct Sink {
    file: Option<File>,
    console: bool,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

fn sink() -> &'static Mutex<Sink> {
    SINK.get_or_init(|| {
        Mutex::new(Sink {
            file: None,
            console: false,
        })
    })
}

/// open the session log file, drop expired logs, and restrict the folder to
/// the current user.
pub(crate) fn init() {
    #[cfg(all(windows, debug_assertions))]
    enable_console_colors();

    let session = open_session_file(Local::now().naive_local());
    match session {
        Some(SessionFile {
            path,
            file,
            removed,
            permission_error,
        }) => {
            if let Ok(mut sink) = sink().lock() {
                sink.file = Some(file);
                sink.console = cfg!(debug_assertions);
            }
            if permission_error {
                // log-only wording; the user-facing copy for this failure is
                // authored by the app.
                warn("could not restrict the log directory to this user: Cannot protect the private directory");
            }
            info(format!(
                "{APP_NAME} {} session log: {}",
                env!("CARGO_PKG_VERSION"),
                path.display()
            ));
            if removed > 0 {
                debug(format!(
                    "removed {removed} log file(s) older than {RETENTION_DAYS} days"
                ));
            }
        }
        None => {
            if let Ok(mut sink) = sink().lock() {
                sink.console = cfg!(debug_assertions);
            }
            warn("log file is unavailable; console logging only");
        }
    }
}

struct SessionFile {
    path: PathBuf,
    file: File,
    removed: usize,
    permission_error: bool,
}

fn open_session_file(now: NaiveDateTime) -> Option<SessionFile> {
    let directory = crate::platform::storage::ensure_app_data_dir()?.join(LOG_DIRECTORY);
    fs::create_dir_all(&directory).ok()?;
    let removed = prune(&directory, now);
    // session files inherit the restricted DACL; older logs are restricted in
    // place so the folder stays private as a whole.
    let permission_error = restrict(&directory).is_err();
    for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
        let _ = restrict(&entry.path());
    }
    let path = directory.join(file_name(now));
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    Some(SessionFile {
        path,
        file,
        removed,
        permission_error,
    })
}

fn restrict(path: &Path) -> Result<(), crate::platform::private::ProtectError> {
    crate::platform::private::protect_directory(path, None)
}

fn file_name(created: NaiveDateTime) -> String {
    format!("{APP_NAME}{EXE_MARKER}{}{SUFFIX}", created.format(STAMP))
}

/// creation time carried by a session log file name.
fn created_at(path: &Path) -> Option<NaiveDateTime> {
    let name = path.file_name()?.to_str()?;
    let stamp = name
        .strip_prefix(APP_NAME)?
        .strip_prefix(EXE_MARKER)?
        .strip_suffix(SUFFIX)?;
    NaiveDateTime::parse_from_str(stamp, STAMP).ok()
}

/// remove session log files at least seven days old; returns how many went.
fn prune(directory: &Path, now: NaiveDateTime) -> usize {
    let Some(cutoff) = now.checked_sub_signed(Duration::days(RETENTION_DAYS)) else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| created_at(&entry.path()).is_some_and(|created| created <= cutoff))
        .filter(|entry| fs::remove_file(entry.path()).is_ok())
        .count()
}

pub(crate) fn debug(message: impl Display) {
    record(Level::Debug, message);
}

pub(crate) fn info(message: impl Display) {
    record(Level::Info, message);
}

pub(crate) fn warn(message: impl Display) {
    record(Level::Warn, message);
}

pub(crate) fn error(message: impl Display) {
    record(Level::Error, message);
}

fn record(level: Level, message: impl Display) {
    let timestamp = Local::now().format("%d-%m-%Y %H:%M:%S");
    let message = message.to_string();
    let Ok(mut sink) = sink().lock() else {
        return;
    };
    let stderr = std::io::stderr();
    let colored = sink.console && stderr.is_terminal();
    for line in message.lines() {
        let entry = format!("{} {timestamp} {line}", level.label());
        if sink.console {
            if colored {
                eprintln!("{}{entry}\x1b[0m", level.color());
            } else {
                eprintln!("{entry}");
            }
        }
        if let Some(file) = &mut sink.file {
            let _ = writeln!(file, "{entry}");
        }
    }
}

#[cfg(all(windows, debug_assertions))]
fn enable_console_colors() {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        STD_ERROR_HANDLE,
    };
    // SAFETY: the standard handle and mode pointer are valid for these calls;
    // redirected stderr simply reports an invalid handle.
    unsafe {
        let handle = GetStdHandle(STD_ERROR_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) != 0 {
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(value: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(value, STAMP).unwrap()
    }

    #[test]
    fn session_file_name_carries_creation_time() {
        let created = stamp("21-02-2026_14_05_03");
        let name = file_name(created);
        let path = Path::new(&name);
        assert_eq!(
            path.file_name().unwrap(),
            "feedless-yt.exe_21-02-2026_14_05_03.log"
        );
        assert_eq!(created_at(path), Some(created));
        assert_eq!(created_at(Path::new("other.log")), None);
    }

    #[test]
    fn prune_removes_only_expired_session_logs() {
        let directory = std::env::temp_dir().join(format!("feedless-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        let now = stamp("21-02-2026_14_05_03");
        let boundary = now - Duration::days(RETENTION_DAYS);
        let fresh = file_name(boundary + Duration::seconds(1));
        let expired = file_name(boundary - Duration::seconds(1));
        for name in [
            fresh.as_str(),
            expired.as_str(),
            "other.log",
            "feedless-yt.exe_not-a-stamp.log",
        ] {
            fs::write(directory.join(name), b"entry").unwrap();
        }

        assert_eq!(prune(&directory, now), 1);
        assert!(directory.join(&fresh).exists());
        assert!(!directory.join(&expired).exists());
        assert!(directory.join("other.log").exists());

        fs::remove_dir_all(&directory).unwrap();
    }
}
