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
#[cfg(any(windows, test))]
#[allow(unused_imports)]
pub(crate) use probe::browser_image_name;
#[cfg(windows)]
pub(crate) use probe::default_browser_running;
pub(crate) use protocol::{BridgeResult, Failure};

#[cfg(test)]
mod tests;
