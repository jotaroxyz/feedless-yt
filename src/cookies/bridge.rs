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
pub(crate) use probe::connector_browser_running;
pub(crate) use protocol::{BridgeResult, Failure};

#[derive(Debug)]
pub(crate) enum CookieError {
    Bridge(Failure),
    Protect(crate::platform::private::ProtectError),
    #[cfg(windows)]
    Command(crate::platform::process::CommandError),
    AppDataDirectory,
    CreateDirectory,
    CreateExtensionFolder,
    Cancelled,
    InstallFiles,
    Executable,
    HostManifest,
    Explorer,
    ExplorerLaunch,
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
impl From<crate::platform::process::CommandError> for CookieError {
    fn from(error: crate::platform::process::CommandError) -> Self {
        Self::Command(error)
    }
}

#[cfg(test)]
mod tests;
