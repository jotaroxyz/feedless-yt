use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reqwest::cookie::Jar;
use url::Url;

use crate::{
    cookies::netscape,
    data::preferences::CookieSource,
    platform::{
        logging,
        private::{protect_directory, random_token},
    },
};

use super::{check_cancel, CookieSourceError, PlaybackError};

pub(super) fn cookie_source_label(source: &CookieSource) -> &'static str {
    match source {
        CookieSource::DefaultBrowser => "default_browser",
        CookieSource::ConnectedBrowser => "connected_browser",
        CookieSource::Chrome => "chrome",
        CookieSource::Edge => "edge",
        CookieSource::Firefox => "firefox",
        CookieSource::Brave => "brave",
        CookieSource::File(_) => "file",
        CookieSource::None => "none",
    }
}

#[cfg(not(windows))]
pub(super) fn default_browser(_: &AtomicBool) -> Result<CookieSource, PlaybackError> {
    Err(CookieSourceError::DefaultBrowserUnsupportedPlatform.into())
}

pub(super) struct PrivateDirectory(pub(super) PathBuf);

impl PrivateDirectory {
    pub(super) fn new(cancel: &AtomicBool) -> Result<Self, PlaybackError> {
        check_cancel(cancel)?;
        let base = crate::platform::storage::ensure_app_data_dir()
            .ok_or(CookieSourceError::AppDataDirectory)?;
        let path = base.join(format!("playback-{}", random_token()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|error| {
                    logging::error(format!(
                        "playback private directory failed stage=create {}",
                        logging::io_error(&error)
                    ));
                    CookieSourceError::PrivateDirectoryCreate
                })?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path).map_err(|error| {
            logging::error(format!(
                "playback private directory failed stage=create {}",
                logging::io_error(&error)
            ));
            CookieSourceError::PrivateDirectoryCreate
        })?;
        let directory = Self(path);
        if let Err(error) = protect_directory(&directory.0, Some(cancel)) {
            if !matches!(error, crate::platform::private::ProtectError::Cancelled) {
                logging::error(format!(
                    "playback private directory failed stage=protect reason={}",
                    error.detail()
                ));
            }
            return Err(error.into());
        }
        Ok(directory)
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        for attempt in 0..3 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return,
                Err(error) if attempt == 2 => {
                    logging::debug(format!(
                        "playback private directory cleanup failed {}",
                        logging::io_error(&error)
                    ));
                }
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

pub(super) fn read_cookie_file(path: &Path) -> Result<Vec<u8>, CookieSourceError> {
    let file = File::open(path).map_err(|error| {
        logging::warn(format!(
            "cookie file failed stage=open {}",
            logging::io_error(&error)
        ));
        CookieSourceError::FileOpen
    })?;
    let metadata = file.metadata().map_err(|error| {
        logging::warn(format!(
            "cookie file failed stage=metadata {}",
            logging::io_error(&error)
        ));
        CookieSourceError::FileInspect
    })?;
    if !metadata.is_file() || metadata.len() > netscape::COOKIE_LIMIT as u64 {
        logging::warn(format!(
            "cookie file rejected reason=not_regular_or_too_large size={} limit={}",
            metadata.len(),
            netscape::COOKIE_LIMIT
        ));
        return Err(CookieSourceError::FileNotRegular);
    }
    let mut bytes = Vec::new();
    file.take(netscape::COOKIE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            logging::warn(format!(
                "cookie file failed stage=read {}",
                logging::io_error(&error)
            ));
            CookieSourceError::FileRead
        })?;
    if bytes.len() > netscape::COOKIE_LIMIT {
        logging::warn(format!(
            "cookie file rejected reason=too_large size={} limit={}",
            bytes.len(),
            netscape::COOKIE_LIMIT
        ));
        return Err(CookieSourceError::FileTooLarge);
    }
    Ok(bytes)
}

pub(super) fn parse_cookies(bytes: &[u8]) -> Result<Vec<netscape::Row<'_>>, CookieSourceError> {
    netscape::parse(bytes, netscape::Policy::file()).map_err(|_| {
        logging::warn("cookie file rejected reason=format");
        CookieSourceError::FileInvalid
    })
}

pub(super) fn load_cookies(jar: &Jar, bytes: &[u8]) -> Result<(), CookieSourceError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for cookie in parse_cookies(bytes)? {
        let domain = cookie.domain.to_ascii_lowercase();
        if domain != "googlevideo.com" && !domain.ends_with(".googlevideo.com") {
            continue;
        }
        if cookie.expires != 0 && cookie.expires <= now {
            continue;
        }
        let unquoted = if cookie.value.starts_with('"') {
            cookie
                .value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
        } else {
            Some(cookie.value)
        };
        if !unquoted.is_some_and(|value| {
            value.bytes().all(
                |byte| matches!(byte, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e),
            )
        }) {
            logging::warn("cookies rejected reason=value_invalid");
            return Err(CookieSourceError::ValueInvalid);
        }
        let url = Url::parse(&format!(
            "{}://{}/",
            if cookie.secure { "https" } else { "http" },
            cookie.domain
        ))
        .map_err(|_| {
            logging::warn("cookies rejected reason=domain_invalid");
            CookieSourceError::DomainInvalid
        })?;
        let mut value = format!("{}={}; Path={}", cookie.name, cookie.value, cookie.path);
        if cookie.subdomains {
            value.push_str(&format!("; Domain={}", cookie.domain));
        }
        if cookie.secure {
            value.push_str("; Secure");
        }
        if cookie.http_only {
            value.push_str("; HttpOnly");
        }
        if cookie.expires != 0 {
            value.push_str(&format!(
                "; Max-Age={}",
                (cookie.expires - now).min(i64::MAX as u64)
            ));
        }
        jar.add_cookie_str(&value, &url);
    }
    Ok(())
}
