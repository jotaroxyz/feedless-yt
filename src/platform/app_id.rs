pub(crate) fn validate(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(17..=20).contains(&trimmed.len()) || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(trimmed.to_owned())
}
