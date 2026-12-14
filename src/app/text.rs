use crate::cookies::bridge::{CookieError, Failure};
use crate::feed::FeedError;
use crate::platform::private::ProtectError;
use crate::platform::process::CommandError;
use crate::platform::storage::{ConfigKind, StorageError};
use crate::playback::stream::{
    CookieSourceError, ExtractionError, ExtractionFailure, PlaybackError, ProxyError, TrackError,
};

pub(crate) const COOKIE_SETUP_COMPLETE: &str = "Connector registered. Load the unpacked extension from the opened folder in your browser's extensions page, sign in to YouTube there if needed, then check the connection.";

pub(crate) const INVALID_VIDEO_ID: &str = "Invalid YouTube video ID";

pub(crate) fn feed(error: &FeedError) -> String {
    match error {
        FeedError::OAuthListener => "could not open a local OAuth callback".into(),
        FeedError::BrowserOpen => "could not open the system browser".into(),
        FeedError::SignInTimeout => "Google sign-in timed out".into(),
        FeedError::SignInStateMismatch => "Google sign-in state did not match".into(),
        FeedError::SignInRejected { message } => message
            .clone()
            .unwrap_or_else(|| "Google sign-in was cancelled".into()),
        FeedError::TokenCache => "OAuth token cache is unavailable".into(),
        FeedError::SubscriptionsShape => "expected an object in subscriptions response".into(),
        FeedError::SubscriptionsInvalid => "invalid subscriptions response".into(),
        FeedError::SubscriptionsMissingItems => "subscriptions response is missing items".into(),
        FeedError::SubscriptionInvalidChannelId => "subscription has an invalid channel ID".into(),
        FeedError::SubscriptionMissingChannelId => "subscription is missing a channel ID".into(),
        FeedError::SubscriptionsPageToken => "invalid or repeated subscriptions page token".into(),
        FeedError::MetadataCancelled => "metadata operation cancelled".into(),
        FeedError::Io(error) => error.to_string(),
        FeedError::Request(error) => error.to_string(),
        FeedError::Url(error) => error.to_string(),
    }
}

pub(crate) fn storage(error: &StorageError) -> String {
    match error {
        StorageError::ClientJson => "OAuth client JSON is not valid JSON".into(),
        StorageError::ClientMissingBlock => "JSON must contain an installed or web client".into(),
        StorageError::ClientPlaceholder => {
            "Replace the placeholder client id and secret in the OAuth client JSON".into()
        }
        StorageError::ClientEmpty => "OAuth client id and secret are required".into(),
        StorageError::ExecutablePath { kind, source } => format!(
            "Could not resolve executable path for {} configuration: {source}",
            config_kind(*kind)
        ),
        StorageError::ExecutableDirectory { kind } => format!(
            "Could not find executable directory for {} configuration",
            config_kind(*kind)
        ),
        StorageError::ClientRead { path, source } => {
            format!(
                "Could not read OAuth client at {}: {source}",
                path.display()
            )
        }
        StorageError::ClientParse { path, cause } => format!(
            "Could not parse OAuth client at {}: {}",
            path.display(),
            storage(cause)
        ),
        StorageError::DiscordAppIdRead => "Could not read Discord app id configuration".into(),
        StorageError::DiscordAppIdInvalid => "Discord app id must be 17 to 20 digits".into(),
        StorageError::DiscordAppIdJson => "Discord app id JSON is not valid JSON".into(),
        StorageError::DiscordAppIdMissing => {
            "Discord app id JSON must contain a client_id or app_id".into()
        }
        StorageError::AppDataMissing => "app data directory is unavailable".into(),
        StorageError::Keyring(error) => error.to_string(),
        StorageError::Technical(error) => error.to_string(),
    }
}

fn config_kind(kind: ConfigKind) -> &'static str {
    match kind {
        ConfigKind::OAuthClient => "OAuth client",
        ConfigKind::DiscordAppId => "Discord app id",
    }
}

pub(crate) fn cookie(error: &CookieError) -> String {
    match error {
        CookieError::Bridge(failure) => cookie_failure(*failure),
        CookieError::Protect(error) => protect(error),
        #[cfg(windows)]
        CookieError::Command(CommandError::Exited) => {
            "Windows could not register the browser connector for the current user".into()
        }
        #[cfg(windows)]
        CookieError::Command(error) => command(error),
        CookieError::AppDataDirectory => "Cannot locate the browser connector app data directory".into(),
        CookieError::CreateDirectory => "Cannot create the browser connector directory".into(),
        CookieError::CreateExtensionFolder => {
            "Cannot create the browser connector extension folder".into()
        }
        CookieError::Cancelled => "Browser connector setup cancelled".into(),
        CookieError::InstallFiles => {
            "Cannot install the bundled browser connector files".into()
        }
        CookieError::Executable => {
            "Cannot locate the application for browser connector setup".into()
        }
        CookieError::HostManifest => "Cannot write the browser connector host manifest".into(),
        CookieError::Explorer => "Cannot locate Windows Explorer".into(),
        CookieError::ExplorerLaunch => {
            "Browser connector installed; open the extension folder in the app data browser-connector directory".into()
        }
        CookieError::Publish => "Cannot publish the private browser connector connection".into(),
    }
}

pub(crate) fn cookie_failure(failure: Failure) -> String {
    match failure {
        Failure::Cancelled => "Playback cancelled".into(),
        Failure::Disconnected => "Browser not connected. Open the browser profile with the Feedless connector, or use Connect browser to set it up.".into(),
        Failure::Timeout => "The browser connector timed out. Open its browser profile and check the connection again.".into(),
        Failure::InvalidResponse => "The browser connector returned invalid cookies. Reload the connector in the browser, then check the connection again.".into(),
        Failure::CookiesUnavailable => "Cannot read YouTube cookies from the connected browser. Check the connector's cookies permission, then check the connection again.".into(),
        Failure::SignInRequired => "You're not signed in to YouTube in that browser profile. Sign in there, then check the connection again.".into(),
    }
}

fn protect(error: &ProtectError) -> String {
    match error {
        ProtectError::Cancelled => "Playback cancelled".into(),
        ProtectError::Permissions => "Cannot protect the private directory".into(),
    }
}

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
        CookieSourceError::FileCreate => "Cannot create the private playback cookie file".into(),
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
