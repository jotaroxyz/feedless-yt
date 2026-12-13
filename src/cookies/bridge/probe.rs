#[cfg(windows)]
use std::sync::atomic::AtomicBool;

/// Process image name for the default HTTPS browser's cookie source, or
/// `None` for unsupported browsers. Used to detect an already-running
/// browser without ever launching one.
#[cfg(any(windows, test))]
pub(crate) fn browser_image_name(
    source: &crate::data::preferences::CookieSource,
) -> Option<&'static str> {
    match source {
        crate::data::preferences::CookieSource::Chrome => Some("chrome.exe"),
        crate::data::preferences::CookieSource::Edge => Some("msedge.exe"),
        crate::data::preferences::CookieSource::Brave => Some("brave.exe"),
        crate::data::preferences::CookieSource::Firefox => Some("firefox.exe"),
        _ => None,
    }
}

/// Whether `tasklist` output contains a process with this image name.
#[cfg(any(windows, test))]
pub(super) fn tasklist_has_image(output: &str, image: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.split(',').next())
        .any(|name| name.trim_matches('"').eq_ignore_ascii_case(image))
}

/// Detect whether the user's default browser is already running. Never
/// launches anything; any failure reads as "not running".
#[cfg(windows)]
pub(crate) fn default_browser_running(cancel: &AtomicBool) -> bool {
    let Ok(source) = crate::playback::stream::default_browser_source(cancel) else {
        return false;
    };
    let Some(image) = browser_image_name(&source) else {
        return false;
    };
    let Ok(mut command) = crate::playback::stream::system_command("tasklist.exe") else {
        return false;
    };
    command.args(["/FO", "CSV", "/NH", "/FI", &format!("IMAGENAME eq {image}")]);
    crate::playback::stream::run_system_command_captured(&mut command, cancel)
        .is_ok_and(|output| tasklist_has_image(&output, image))
}
