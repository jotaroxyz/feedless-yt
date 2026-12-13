mod client;
mod discovery;
mod framing;
mod host;
mod install;
mod probe;
mod protocol;

#[cfg(windows)]
pub(crate) use client::snapshot_result;
#[cfg(windows)]
pub(crate) use discovery::connector_directory;
#[cfg(windows)]
pub(crate) use host::startup;
#[cfg(windows)]
pub(crate) use install::install_and_open;
#[cfg(windows)]
pub(crate) use probe::default_browser_running;
pub(crate) use protocol::{BridgeResult, Failure};

/// Why a browser-connector operation failed. Identity and structured
/// detail only: the app decides what the user reads.
#[derive(Debug)]
pub(crate) enum CookieError {
    /// the connector reported a protocol failure
    Bridge(Failure),
    /// the private directory could not be restricted
    Protect(crate::platform::private::ProtectError),
    /// a bounded subprocess failed
    #[cfg(windows)]
    Command(crate::playback::stream::CommandError),
    /// the connector app data directory is unavailable
    AppDataDirectory,
    /// a connector directory could not be created
    CreateDirectory,
    /// the bundled extension folder could not be created
    CreateExtensionFolder,
    /// setup was cancelled
    Cancelled,
    /// the bundled extension files could not be written
    InstallFiles,
    /// the running executable could not be located
    Executable,
    /// the host manifest could not be written
    HostManifest,
    /// Windows explorer could not be located
    Explorer,
    /// the extension folder could not be opened
    ExplorerLaunch,
    /// the discovery file could not be published
    Publish,
}

impl From<Failure> for CookieError {
    fn from(failure: Failure) -> Self {
        Self::Bridge(failure)
    }
}

impl From<crate::platform::private::ProtectError> for CookieError {
    fn from(error: crate::platform::private::ProtectError) -> Self {
        Self::Protect(error)
    }
}

#[cfg(windows)]
impl From<crate::playback::stream::CommandError> for CookieError {
    fn from(error: crate::playback::stream::CommandError) -> Self {
        Self::Command(error)
    }
}

#[cfg(test)]
mod tests;
