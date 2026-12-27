pub(crate) fn update(error: &str) -> String {
    let error = error.trim();
    let mut chars = error.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Could not complete the update".into(),
    }
}
