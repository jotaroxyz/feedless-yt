#[cfg(windows)]
use crate::cookies::session::SnapshotError;
use crate::platform::private::ProtectError;

#[cfg(windows)]
pub(crate) fn cookie_failure(failure: SnapshotError) -> String {
    match failure {
        SnapshotError::SignInRequired => {
            "You're not signed in to YouTube. Sign in to YouTube, then try again.".into()
        }
        SnapshotError::Invalid => {
            "YouTube returned an invalid session. Sign in to YouTube again.".into()
        }
        SnapshotError::Storage => {
            "Cannot save the YouTube session; check the app data folder and try again.".into()
        }
        SnapshotError::Unavailable => {
            "The in-app sign-in window is unavailable. Check the Edge WebView2 Runtime and retry."
                .into()
        }
    }
}

pub(super) fn protect(error: &ProtectError) -> String {
    match error {
        ProtectError::Cancelled => "Playback cancelled".into(),
        ProtectError::Permissions { .. } => "Cannot protect the private directory".into(),
    }
}
