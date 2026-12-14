use std::path::PathBuf;

mod app_data;
mod config;
mod credentials;
#[cfg(test)]
mod tests;

pub(crate) use app_data::{
    clear_local_data, ensure_app_data_dir, load_preferences, load_state, preferences_path,
    save_json, state_path,
};
#[cfg(test)]
pub(crate) use config::load_client;
pub(crate) use config::{discover_client, discover_discord_app_id};
pub(crate) use credentials::{delete_credentials, load_credentials, save_credentials};

#[derive(Clone, Copy, Debug)]
pub(crate) enum ConfigKind {
    OAuthClient,
    DiscordAppId,
}

#[derive(Debug)]
pub(crate) enum StorageError {
    ClientJson,
    ClientMissingBlock,
    ClientWebApplication,
    ClientPlaceholder,
    ClientEmpty,
    ExecutablePath {
        kind: ConfigKind,
        source: std::io::Error,
    },
    ExecutableDirectory {
        kind: ConfigKind,
    },
    ClientRead {
        path: PathBuf,
        source: std::io::Error,
    },
    ClientParse {
        path: PathBuf,
        cause: Box<StorageError>,
    },
    DiscordAppIdRead,
    DiscordAppIdInvalid,
    DiscordAppIdJson,
    DiscordAppIdMissing,
    AppDataMissing,
    Keyring(keyring::Error),
    Technical(anyhow::Error),
}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        Self::Technical(error.into())
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(error: serde_json::Error) -> Self {
        Self::Technical(error.into())
    }
}

impl From<keyring::Error> for StorageError {
    fn from(error: keyring::Error) -> Self {
        Self::Keyring(error)
    }
}

type Result<T> = std::result::Result<T, StorageError>;
