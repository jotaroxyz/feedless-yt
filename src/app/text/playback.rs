use crate::platform::process::CommandError;
use crate::playback::stream::{
    CookieSourceError, ExtractionError, ExtractionFailure, PlaybackError, ProxyError, TrackError,
};

use super::cookies::{cookie_failure, protect};
use super::INVALID_VIDEO_ID;

pub(crate) fn command(error: &CommandError) -> String {
    match error {
        CommandError::Cancelled => "Playback cancelled".into(),
        CommandError::Start => {
            "Cannot start playback helper; check its installation and permissions".into()
        }
        CommandError::OutputPipe => "Cannot read playback helper output".into(),
        CommandError::ErrorPipe => "Cannot read playback helper errors".into(),
        CommandError::OutputReader => "Cannot start playback output reader".into(),
        CommandError::ErrorReader => "Cannot start playback error reader".into(),
        CommandError::OutputLimit => {
            "Playback helper output exceeded the safety limit; update yt-dlp and retry".into()
        }
        CommandError::Timeout => {
            "Playback helper timed out; check the connection and Cookies setting".into()
        }
        CommandError::Wait => "Cannot wait for the playback helper".into(),
        CommandError::UnreadableOutput => "Cannot read bounded playback helper output".into(),
        CommandError::UnreadableErrors => "Cannot read bounded playback helper errors".into(),
        CommandError::SystemTools => "Cannot locate Windows system tools".into(),
        CommandError::Exited => "Windows system command failed".into(),
    }
}

pub(crate) fn playback(error: &PlaybackError) -> String {
    match error {
        PlaybackError::VideoId => INVALID_VIDEO_ID.into(),
        PlaybackError::Cancelled => "Playback cancelled".into(),
        PlaybackError::Cookies(error) => cookie_source(error),
        PlaybackError::Extraction(error) => extraction_error(error),
        PlaybackError::Command(error) => command(error),
        PlaybackError::Proxy(error) => proxy(error),
        PlaybackError::Tracks(error) => tracks(error),
    }
}

fn cookie_source(error: &CookieSourceError) -> String {
    match error {
        #[cfg(not(windows))]
        CookieSourceError::ConnectedBrowserUnsupported => {
            "Connected browser cookies are available on Windows; select a browser or file in Cookies settings".into()
        }
        CookieSourceError::DefaultBrowserUnidentified => {
            "Cannot identify the default HTTPS browser; select a browser or file in Cookies settings".into()
        }
        #[cfg(not(windows))]
        CookieSourceError::DefaultBrowserUnsupportedPlatform => {
            "Select a browser or file in Cookies settings on this platform".into()
        }
        CookieSourceError::DefaultBrowserUnsupported => {
            "The default HTTPS browser is unsupported; select a browser or file in Cookies settings".into()
        }
        CookieSourceError::Protect(error) => protect(error),
        CookieSourceError::AppDataDirectory => "Cannot create the app data directory".into(),
        CookieSourceError::PrivateDirectoryCreate => {
            "Cannot create a private playback directory".into()
        }
        CookieSourceError::FileOpen => {
            "Cannot open the selected cookie file; check the Cookies setting".into()
        }
        CookieSourceError::FileInspect => "Cannot inspect the cookie file".into(),
        CookieSourceError::FileNotRegular => {
            "Cookies must be a regular Netscape file no larger than 4 MiB".into()
        }
        CookieSourceError::FileRead => "Cannot read the cookie file".into(),
        CookieSourceError::FileTooLarge => "Cookie file exceeded the 4 MiB limit".into(),
        CookieSourceError::FileInvalid => {
            "Invalid Netscape cookie file; export a fresh file in Cookies settings".into()
        }
        CookieSourceError::ValueInvalid => {
            "Invalid playback cookie value; export a fresh Netscape file in Cookies settings".into()
        }
        CookieSourceError::DomainInvalid => "Invalid cookie domain in Netscape file".into(),
        #[cfg(windows)]
        CookieSourceError::FileCreate => "Cannot create the private playback cookie file".into(),
        #[cfg(windows)]
        CookieSourceError::FileWrite => "Cannot write the private playback cookie file".into(),
        CookieSourceError::Connector(failure) => cookie_failure(*failure),
    }
}

fn extraction_error(error: &ExtractionError) -> String {
    match error {
        ExtractionError::Failed(failure) => extraction(*failure),
        ExtractionError::HelperMissing => {
            "Install yt-dlp beside the application or on PATH, then retry playback".into()
        }
        ExtractionError::Metadata => {
            "yt-dlp returned invalid video metadata; update yt-dlp and retry".into()
        }
    }
}

fn proxy(error: &ProxyError) -> String {
    match error {
        ProxyError::Networking => "Cannot initialize secure playback networking".into(),
        ProxyError::Runtime => "Cannot initialize playback networking runtime".into(),
        ProxyError::Bind => "Cannot bind the local playback server".into(),
        ProxyError::Configure => "Cannot configure the local playback server".into(),
        ProxyError::Address => "Cannot read the local playback address".into(),
        ProxyError::Worker => "Cannot start a playback server worker".into(),
        ProxyError::Cancellation => "Cannot start playback cancellation monitoring".into(),
    }
}

fn tracks(error: &TrackError) -> String {
    match error {
        TrackError::Live => "Live and upcoming streams are not supported by direct playback".into(),
        TrackError::NoSupported => {
            "No supported direct VP9/AVC video with AAC/Opus audio is available; update yt-dlp or try another video".into()
        }
        TrackError::UnsupportedUrl => "Unsupported playback URL".into(),
    }
}

fn extraction(failure: ExtractionFailure) -> String {
    match failure {
        ExtractionFailure::CookieDatabase => "Cannot read the selected browser cookies; choose Connected browser and use Connect browser for Chromium browsers, or select a fresh Netscape file in Cookies settings".into(),
        ExtractionFailure::SignInRequired => "YouTube requires an eligible signed-in account; sign in to YouTube in the connected browser profile or select its fresh Netscape file in Cookies settings".into(),
        ExtractionFailure::JavaScriptRuntime => "yt-dlp needs a supported JavaScript runtime; install one supported by your yt-dlp version, then retry playback".into(),
        ExtractionFailure::Challenge => "yt-dlp could not solve YouTube's playback challenge; update yt-dlp and its supported JavaScript runtime, then retry playback".into(),
        ExtractionFailure::Unavailable => {
            "This video is unavailable to the selected account or region".into()
        }
        ExtractionFailure::Other { cookies: true } => "Cannot resolve playback; update yt-dlp, check the connection and Cookies setting, then retry".into(),
        ExtractionFailure::Other { cookies: false } => "Cannot resolve anonymous playback; update yt-dlp or select a signed-in browser in Cookies settings".into(),
    }
}
