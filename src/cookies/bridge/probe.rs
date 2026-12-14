#[cfg(any(windows, test))]
use crate::platform::browser::Browser;
#[cfg(windows)]
use std::sync::atomic::AtomicBool;

#[cfg(windows)]
const TASKLIST_OUTPUT_LIMIT: usize = 64 * 1024;

#[cfg(any(windows, test))]
pub(super) fn connector_browser_images() -> [&'static str; 3] {
    [Browser::Chrome, Browser::Edge, Browser::Brave].map(Browser::image_name)
}

#[cfg(any(windows, test))]
pub(super) fn tasklist_has_image(output: &str, image: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.split(',').next())
        .any(|name| name.trim_matches('"').eq_ignore_ascii_case(image))
}

#[cfg(any(windows, test))]
pub(super) fn tasklist_has_connector_browser(output: &str) -> bool {
    connector_browser_images()
        .into_iter()
        .any(|image| tasklist_has_image(output, image))
}

#[cfg(windows)]
pub(crate) fn connector_browser_running(cancel: &AtomicBool) -> bool {
    let Ok(mut command) = crate::platform::process::system_command("tasklist.exe") else {
        return false;
    };
    command.args(["/FO", "CSV", "/NH"]);
    let Ok(captured) = crate::platform::process::run_system_command_captured(
        &mut command,
        cancel,
        TASKLIST_OUTPUT_LIMIT,
    ) else {
        return false;
    };
    tasklist_has_connector_browser(&captured)
}
