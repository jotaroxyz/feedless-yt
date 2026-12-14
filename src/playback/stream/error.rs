use crate::cookies::bridge;
use crate::platform::private::ProtectError;
use crate::platform::process::CommandError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtractionFailure {
    CookieDatabase,
    SignInRequired,
    JavaScriptRuntime,
    Challenge,
    Unavailable,
    Other { cookies: bool },
}

#[derive(Debug)]
pub(crate) enum ExtractionError {
    Failed(ExtractionFailure),
    HelperMissing,
    Metadata,
}

#[derive(Debug)]
pub(crate) enum CookieSourceError {
    #[cfg(not(windows))]
    ConnectedBrowserUnsupported,
    DefaultBrowserUnidentified,
    #[cfg(not(windows))]
    DefaultBrowserUnsupportedPlatform,
    DefaultBrowserUnsupported,
    Protect(ProtectError),
    AppDataDirectory,
    PrivateDirectoryCreate,
    FileOpen,
    FileInspect,
    FileNotRegular,
    FileRead,
    FileTooLarge,
    FileInvalid,
    ValueInvalid,
    DomainInvalid,
    #[cfg(windows)]
    FileCreate,
    #[cfg(windows)]
    FileWrite,
    Connector(bridge::Failure),
}

#[derive(Debug)]
pub(crate) enum ProxyError {
    Networking,
    Runtime,
    Bind,
    Configure,
    Address,
    Worker,
    Cancellation,
}

#[derive(Debug)]
pub(crate) enum TrackError {
    Live,
    NoSupported,
    UnsupportedUrl,
}

#[derive(Debug)]
pub(crate) enum PlaybackError {
    VideoId,
    Cancelled,
    Cookies(CookieSourceError),
    Extraction(ExtractionError),
    Command(CommandError),
    Proxy(ProxyError),
    Tracks(TrackError),
}

impl From<CommandError> for PlaybackError {
    fn from(error: CommandError) -> Self {
        Self::Command(error)
    }
}

impl From<bridge::Failure> for PlaybackError {
    fn from(failure: bridge::Failure) -> Self {
        Self::Cookies(CookieSourceError::Connector(failure))
    }
}

impl From<ProtectError> for PlaybackError {
    fn from(error: ProtectError) -> Self {
        Self::Cookies(CookieSourceError::Protect(error))
    }
}

impl From<crate::data::model::InvalidVideoId> for PlaybackError {
    fn from(_: crate::data::model::InvalidVideoId) -> Self {
        Self::VideoId
    }
}

impl From<CookieSourceError> for PlaybackError {
    fn from(error: CookieSourceError) -> Self {
        Self::Cookies(error)
    }
}

impl From<ExtractionError> for PlaybackError {
    fn from(error: ExtractionError) -> Self {
        Self::Extraction(error)
    }
}

impl From<ExtractionFailure> for PlaybackError {
    fn from(failure: ExtractionFailure) -> Self {
        Self::Extraction(ExtractionError::Failed(failure))
    }
}

impl From<ProxyError> for PlaybackError {
    fn from(error: ProxyError) -> Self {
        Self::Proxy(error)
    }
}

impl From<TrackError> for PlaybackError {
    fn from(error: TrackError) -> Self {
        Self::Tracks(error)
    }
}

impl From<bridge::Failure> for CookieSourceError {
    fn from(failure: bridge::Failure) -> Self {
        Self::Connector(failure)
    }
}

impl From<ProtectError> for CookieSourceError {
    fn from(error: ProtectError) -> Self {
        Self::Protect(error)
    }
}
