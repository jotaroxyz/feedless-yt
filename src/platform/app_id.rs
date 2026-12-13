// Discord application ids: 17 to 20 ASCII digits.
// compiled into the app and into build.rs (via include!) from this one file.

/// trimmed app id, or `None` when it is not 17 to 20 ASCII digits.
pub(crate) fn validate(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(17..=20).contains(&trimmed.len()) || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(trimmed.to_owned())
}
