use crate::cookies::bridge::{CookieError, Failure};
use crate::platform::private::ProtectError;
#[cfg(windows)]
use crate::platform::process::CommandError;

#[cfg(windows)]
use super::playback::command;

const SETUP_CANCELLED: &str = "Browser connector setup cancelled";

pub(crate) fn cookie(error: &CookieError) -> String {
    match error {
        CookieError::Bridge(failure) => cookie_failure(*failure),
        CookieError::Protect(ProtectError::Cancelled) => SETUP_CANCELLED.into(),
        CookieError::Protect(error) => protect(error),
        #[cfg(windows)]
        CookieError::Command(CommandError::Exited) => {
            "Windows could not register the browser connector for the current user".into()
        }
        #[cfg(windows)]
        CookieError::Command(CommandError::Cancelled) => SETUP_CANCELLED.into(),
        #[cfg(windows)]
        CookieError::Command(error) => command(error),
        CookieError::AppDataDirectory => "Cannot locate the browser connector app data directory".into(),
        CookieError::CreateDirectory => "Cannot create the browser connector directory".into(),
        CookieError::CreateExtensionFolder => {
            "Cannot create the browser connector extension folder".into()
        }
        CookieError::Cancelled => SETUP_CANCELLED.into(),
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

pub(super) fn protect(error: &ProtectError) -> String {
    match error {
        ProtectError::Cancelled => "Playback cancelled".into(),
        ProtectError::Permissions => "Cannot protect the private directory".into(),
    }
}
