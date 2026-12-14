use crate::platform::storage::{ConfigKind, StorageError};

pub(crate) fn storage(error: &StorageError) -> String {
    match error {
        StorageError::ClientJson => "OAuth client JSON is not valid JSON".into(),
        StorageError::ClientMissingBlock => "JSON must contain an installed or web client".into(),
        StorageError::ClientWebApplication => {
            "That OAuth client is a web application. Create a desktop OAuth client and try again."
                .into()
        }
        StorageError::ClientPlaceholder => {
            "Replace the placeholder client id and secret in the OAuth client JSON".into()
        }
        StorageError::ClientEmpty => "OAuth client id and secret are required".into(),
        StorageError::ExecutablePath { kind, source } => format!(
            "Could not resolve executable path for {} configuration: {source}",
            config_kind(*kind)
        ),
        StorageError::ExecutableDirectory { kind } => format!(
            "Could not find executable directory for {} configuration",
            config_kind(*kind)
        ),
        StorageError::ClientRead { path, source } => {
            format!(
                "Could not read OAuth client at {}: {source}",
                path.display()
            )
        }
        StorageError::ClientParse { path, cause } => format!(
            "Could not parse OAuth client at {}: {}",
            path.display(),
            storage(cause)
        ),
        StorageError::DiscordAppIdRead => "Could not read Discord app id configuration".into(),
        StorageError::DiscordAppIdInvalid => "Discord app id must be 17 to 20 digits".into(),
        StorageError::DiscordAppIdJson => "Discord app id JSON is not valid JSON".into(),
        StorageError::DiscordAppIdMissing => {
            "Discord app id JSON must contain a client_id or app_id".into()
        }
        StorageError::AppDataMissing => "app data directory is unavailable".into(),
        StorageError::Keyring(error) => error.to_string(),
        StorageError::Technical(error) => error.to_string(),
    }
}

fn config_kind(kind: ConfigKind) -> &'static str {
    match kind {
        ConfigKind::OAuthClient => "OAuth client",
        ConfigKind::DiscordAppId => "Discord app id",
    }
}
