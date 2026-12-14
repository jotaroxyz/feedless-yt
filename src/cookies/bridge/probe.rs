#[cfg(windows)]
use std::sync::atomic::AtomicBool;

#[cfg(any(windows, test))]
pub(crate) fn browser_image_name(
    source: &crate::data::preferences::CookieSource,
) -> Option<&'static str> {
    crate::platform::browser::Browser::from_source(source).map(|browser| browser.image_name())
}

#[cfg(any(windows, test))]
pub(super) fn tasklist_has_image(output: &str, image: &str) -> bool {
    output
        .lines()
        .filter_map(|line| line.split(',').next())
        .any(|name| name.trim_matches('"').eq_ignore_ascii_case(image))
}

#[cfg(windows)]
pub(crate) fn default_browser_running(cancel: &AtomicBool) -> bool {
    let Ok(source) = crate::platform::browser::default_source(cancel) else {
        return false;
    };
    let Some(image) = browser_image_name(&source) else {
        return false;
    };
    let Ok(mut command) = crate::platform::process::system_command("tasklist.exe") else {
        return false;
    };
    command.args(["/FO", "CSV", "/NH", "/FI", &format!("IMAGENAME eq {image}")]);
    crate::platform::process::run_system_command_captured(&mut command, cancel)
        .is_ok_and(|output| tasklist_has_image(&output, image))
}
