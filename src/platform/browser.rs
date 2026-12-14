use crate::data::preferences::CookieSource;

#[cfg(windows)]
use std::{sync::atomic::AtomicBool, time::Duration};

#[cfg(windows)]
use super::process::{capture, system_command, CommandError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Browser {
    Chrome,
    Edge,
    Firefox,
    Brave,
}

impl Browser {
    pub(crate) fn from_source(source: &CookieSource) -> Option<Self> {
        match source {
            CookieSource::Chrome => Some(Self::Chrome),
            CookieSource::Edge => Some(Self::Edge),
            CookieSource::Firefox => Some(Self::Firefox),
            CookieSource::Brave => Some(Self::Brave),
            CookieSource::DefaultBrowser | CookieSource::ConnectedBrowser => None,
            CookieSource::File(_) | CookieSource::None => None,
        }
    }

    pub(crate) fn source(self) -> CookieSource {
        match self {
            Self::Chrome => CookieSource::Chrome,
            Self::Edge => CookieSource::Edge,
            Self::Firefox => CookieSource::Firefox,
            Self::Brave => CookieSource::Brave,
        }
    }

    pub(crate) fn cookie_args(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["--cookies-from-browser", "chrome"],
            Self::Edge => &["--cookies-from-browser", "edge"],
            Self::Firefox => &["--cookies-from-browser", "firefox"],
            Self::Brave => &["--cookies-from-browser", "brave"],
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn from_prog_id(prog_id: &str) -> Option<Self> {
        let prog_id = prog_id.to_ascii_lowercase();
        if prog_id == "chromehtml" || prog_id.starts_with("chromehtml.") {
            Some(Self::Chrome)
        } else if prog_id == "msedgehtm" || prog_id.starts_with("msedgehtm.") {
            Some(Self::Edge)
        } else if prog_id == "firefoxurl" || prog_id.starts_with("firefoxurl-") {
            Some(Self::Firefox)
        } else if prog_id == "bravehtml" || prog_id.starts_with("bravehtml.") {
            Some(Self::Brave)
        } else {
            None
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn image_name(self) -> &'static str {
        match self {
            Self::Chrome => "chrome.exe",
            Self::Edge => "msedge.exe",
            Self::Firefox => "firefox.exe",
            Self::Brave => "brave.exe",
        }
    }
}

#[cfg(windows)]
#[derive(Debug)]
pub(crate) enum DetectionError {
    Unidentified,
    Unsupported,
    Command(CommandError),
}

#[cfg(not(windows))]
#[derive(Debug)]
pub(crate) enum DetectionError {
    UnsupportedPlatform,
}

#[cfg(windows)]
impl From<CommandError> for DetectionError {
    fn from(error: CommandError) -> Self {
        Self::Command(error)
    }
}

#[cfg(windows)]
pub(crate) fn default_source(cancel: &AtomicBool) -> Result<CookieSource, DetectionError> {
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
                return Browser::from_prog_id(fields[2])
                    .map(Browser::source)
                    .ok_or(DetectionError::Unsupported);
            }
        }
    }
    Err(DetectionError::Unidentified)
}

#[cfg(not(windows))]
pub(crate) fn default_source(_: &AtomicBool) -> Result<CookieSource, DetectionError> {
    Err(DetectionError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::Browser;
    use crate::data::preferences::CookieSource;

    #[test]
    fn prog_ids_and_image_names_map_named_browsers() {
        for (prog_id, browser) in [
            ("ChromeHTML", Browser::Chrome),
            ("MSEdgeHTM", Browser::Edge),
            ("FirefoxURL-1234", Browser::Firefox),
            ("BraveHTML", Browser::Brave),
        ] {
            assert_eq!(Browser::from_prog_id(prog_id), Some(browser));
            assert_eq!(Browser::from_source(&browser.source()), Some(browser));
        }
        assert_eq!(Browser::from_prog_id("OtherHTML"), None);
        for source in [
            CookieSource::DefaultBrowser,
            CookieSource::ConnectedBrowser,
            CookieSource::File(Default::default()),
            CookieSource::None,
        ] {
            assert_eq!(Browser::from_source(&source), None);
        }
    }
}
