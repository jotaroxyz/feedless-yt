use crate::data::preferences::CookieSource;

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

    pub(crate) fn cookie_args(self) -> &'static [&'static str] {
        match self {
            Self::Chrome => &["--cookies-from-browser", "chrome"],
            Self::Edge => &["--cookies-from-browser", "edge"],
            Self::Firefox => &["--cookies-from-browser", "firefox"],
            Self::Brave => &["--cookies-from-browser", "brave"],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Browser;
    use crate::data::preferences::CookieSource;

    #[test]
    fn named_browsers_map_to_yt_dlp_sources() {
        for (source, browser, args) in [
            (
                CookieSource::Chrome,
                Browser::Chrome,
                ["--cookies-from-browser", "chrome"],
            ),
            (
                CookieSource::Edge,
                Browser::Edge,
                ["--cookies-from-browser", "edge"],
            ),
            (
                CookieSource::Firefox,
                Browser::Firefox,
                ["--cookies-from-browser", "firefox"],
            ),
            (
                CookieSource::Brave,
                Browser::Brave,
                ["--cookies-from-browser", "brave"],
            ),
        ] {
            assert_eq!(Browser::from_source(&source), Some(browser));
            assert_eq!(browser.cookie_args(), args);
        }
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
