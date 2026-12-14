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
    platform::private::{protect_directory, random_token},
};

use super::{check_cancel, CookieSourceError, PlaybackError};
#[cfg(windows)]
use crate::platform::logging;

pub(super) fn cookie_source_label(source: &CookieSource) -> &'static str {
    match source {
        CookieSource::DefaultBrowser => "the default browser",
        CookieSource::ConnectedBrowser => "the connected browser",
        CookieSource::Chrome => "Chrome cookies",
        CookieSource::Edge => "Edge cookies",
        CookieSource::Firefox => "Firefox cookies",
        CookieSource::Brave => "Brave cookies",
        CookieSource::File(_) => "the selected cookie file",
        CookieSource::None => "no cookies",
    }
}

#[cfg(windows)]
pub(super) fn live_connector_cookies(
    cancel: &AtomicBool,
    fresh_connector_cookies: &mut Option<Vec<u8>>,
) -> crate::cookies::bridge::BridgeResult<Vec<u8>> {
    let bytes = crate::cookies::bridge::snapshot_result(cancel)?;
    *fresh_connector_cookies = Some(bytes.clone());
    Ok(bytes)
}

#[cfg(windows)]
pub(super) fn connector_cookies(
    cancel: &AtomicBool,
    session_path: Option<&Path>,
    fresh_connector_cookies: &mut Option<Vec<u8>>,
) -> Result<(Vec<u8>, bool), PlaybackError> {
    let cached = || session_path.and_then(|path| crate::cookies::cache::load(path, Some(cancel)));
    if let Some(bytes) = cached() {
        logging::debug("using the remembered browser session for cookies");
        return Ok((bytes, true));
    }
    logging::debug("no remembered browser session; asking the connector for cookies");
    match live_connector_cookies(cancel, fresh_connector_cookies) {
        Ok(bytes) => Ok((bytes, false)),
        Err(failure) if failure.cache_fallback_allowed() => {
            logging::debug(format!(
                "connector unavailable ({failure:?}); retrying with the remembered browser session"
            ));
            match cached() {
                Some(bytes) => Ok((bytes, true)),
                None => Err(failure.into()),
            }
        }
        Err(failure) => Err(failure.into()),
    }
}

#[cfg(windows)]
pub(super) fn default_browser(cancel: &AtomicBool) -> Result<CookieSource, PlaybackError> {
    use crate::platform::browser::DetectionError;
    crate::platform::browser::default_source(cancel).map_err(|error| match error {
        DetectionError::Unidentified => CookieSourceError::DefaultBrowserUnidentified.into(),
        DetectionError::Unsupported => CookieSourceError::DefaultBrowserUnsupported.into(),
        DetectionError::Command(error) => error.into(),
    })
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
                .map_err(|_| CookieSourceError::PrivateDirectoryCreate)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path).map_err(|_| CookieSourceError::PrivateDirectoryCreate)?;
        let directory = Self(path);
        protect_directory(&directory.0, Some(cancel))?;
        Ok(directory)
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        for _ in 0..3 {
            match fs::remove_dir_all(&self.0) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

pub(super) fn read_cookie_file(path: &Path) -> Result<Vec<u8>, CookieSourceError> {
    let file = File::open(path).map_err(|_| CookieSourceError::FileOpen)?;
    let metadata = file
        .metadata()
        .map_err(|_| CookieSourceError::FileInspect)?;
    if !metadata.is_file() || metadata.len() > netscape::COOKIE_LIMIT as u64 {
        return Err(CookieSourceError::FileNotRegular);
    }
    let mut bytes = Vec::new();
    file.take(netscape::COOKIE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CookieSourceError::FileRead)?;
    if bytes.len() > netscape::COOKIE_LIMIT {
        return Err(CookieSourceError::FileTooLarge);
    }
    Ok(bytes)
}

pub(super) fn parse_cookies(bytes: &[u8]) -> Result<Vec<netscape::Row<'_>>, CookieSourceError> {
    netscape::parse(bytes, netscape::Policy::file()).map_err(|_| CookieSourceError::FileInvalid)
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
            return Err(CookieSourceError::ValueInvalid);
        }
        let url = Url::parse(&format!(
            "{}://{}/",
            if cookie.secure { "https" } else { "http" },
            cookie.domain
        ))
        .map_err(|_| CookieSourceError::DomainInvalid)?;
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
