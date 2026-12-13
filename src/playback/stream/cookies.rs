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

#[cfg(windows)]
use crate::platform::logging;

#[cfg(windows)]
use super::extract::{capture, system_command};
use super::{check_cancel, PlaybackError};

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

/// Prefer a valid remembered session so routine playback does not wait on the
/// browser connector; fall back to a live snapshot, then to the cache again
/// when the connector is merely unavailable. Returns (bytes, used_cached).
#[cfg(windows)]
pub(super) fn connector_cookies(
    cancel: &AtomicBool,
    fresh_connector_cookies: &mut Option<Vec<u8>>,
) -> Result<(Vec<u8>, bool), PlaybackError> {
    if let Some(bytes) = crate::cookies::cache::load(Some(cancel)) {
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
            match crate::cookies::cache::load(Some(cancel)) {
                Some(bytes) => Ok((bytes, true)),
                None => Err(PlaybackError::Cookies(failure)),
            }
        }
        Err(failure) => Err(PlaybackError::Cookies(failure)),
    }
}

#[cfg(windows)]
pub(crate) fn default_browser_source(cancel: &AtomicBool) -> Result<CookieSource, PlaybackError> {
    default_browser(cancel)
}

#[cfg(windows)]
pub(super) fn default_browser(cancel: &AtomicBool) -> Result<CookieSource, PlaybackError> {
    let mut command = system_command("reg.exe")?;
    command.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        "/v",
        "ProgId",
    ]);
    let output = capture(&mut command, cancel, Duration::from_secs(5), 8192, 8192)?;
    if output.success {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() == 3
                && fields[0].eq_ignore_ascii_case("ProgId")
                && fields[1] == "REG_SZ"
            {
                return browser_progid(fields[2]);
            }
        }
    }
    Err(PlaybackError::DefaultBrowserUnidentified)
}

#[cfg(not(windows))]
pub(super) fn default_browser(_: &AtomicBool) -> Result<CookieSource, PlaybackError> {
    Err(PlaybackError::DefaultBrowserUnsupportedPlatform)
}

#[cfg(any(windows, test))]
pub(super) fn browser_progid(progid: &str) -> Result<CookieSource, PlaybackError> {
    let progid = progid.to_ascii_lowercase();
    if progid == "chromehtml" || progid.starts_with("chromehtml.") {
        Ok(CookieSource::Chrome)
    } else if progid == "msedgehtm" || progid.starts_with("msedgehtm.") {
        Ok(CookieSource::Edge)
    } else if progid == "firefoxurl" || progid.starts_with("firefoxurl-") {
        Ok(CookieSource::Firefox)
    } else if progid == "bravehtml" || progid.starts_with("bravehtml.") {
        Ok(CookieSource::Brave)
    } else {
        Err(PlaybackError::DefaultBrowserUnsupported)
    }
}

pub(super) struct PrivateDirectory(pub(super) PathBuf);

impl PrivateDirectory {
    pub(super) fn new(cancel: &AtomicBool) -> Result<Self, PlaybackError> {
        check_cancel(cancel)?;
        let base = crate::platform::storage::ensure_app_data_dir()
            .ok_or(PlaybackError::AppDataDirectory)?;
        let path = base.join(format!("playback-{}", random_token()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|_| PlaybackError::PrivateDirectoryCreate)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path).map_err(|_| PlaybackError::PrivateDirectoryCreate)?;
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

pub(super) fn read_cookie_file(path: &Path) -> Result<Vec<u8>, PlaybackError> {
    let file = File::open(path).map_err(|_| PlaybackError::CookieFileOpen)?;
    let metadata = file
        .metadata()
        .map_err(|_| PlaybackError::CookieFileInspect)?;
    if !metadata.is_file() || metadata.len() > netscape::COOKIE_LIMIT as u64 {
        return Err(PlaybackError::CookieFileNotRegular);
    }
    let mut bytes = Vec::new();
    file.take(netscape::COOKIE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| PlaybackError::CookieFileRead)?;
    if bytes.len() > netscape::COOKIE_LIMIT {
        return Err(PlaybackError::CookieFileTooLarge);
    }
    Ok(bytes)
}

/// the user-selected file may hold any domain and needs no YouTube session
pub(super) fn parse_cookies(bytes: &[u8]) -> Result<Vec<netscape::Row<'_>>, PlaybackError> {
    netscape::parse(bytes, netscape::Policy::file()).map_err(|_| PlaybackError::CookieFileInvalid)
}

pub(super) fn load_cookies(jar: &Jar, bytes: &[u8]) -> Result<(), PlaybackError> {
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
        // validate the cookie-value grammar before adding Set-Cookie attributes; keep quotes intact.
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
            return Err(PlaybackError::CookieValueInvalid);
        }
        let url = Url::parse(&format!(
            "{}://{}/",
            if cookie.secure { "https" } else { "http" },
            cookie.domain
        ))
        .map_err(|_| PlaybackError::CookieDomainInvalid)?;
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
