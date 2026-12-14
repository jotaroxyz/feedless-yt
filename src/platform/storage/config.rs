use super::{ConfigKind, Result, StorageError};
use crate::data::auth::OAuthClient;
use crate::platform::app_id;
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn parse_client(input: &str) -> Result<OAuthClient> {
    #[derive(Deserialize)]
    struct File {
        installed: Option<Installed>,
        web: Option<serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct Installed {
        client_id: String,
        client_secret: String,
    }
    let file: File = serde_json::from_str(input).map_err(|_| StorageError::ClientJson)?;
    let value = match (file.installed, file.web) {
        (Some(installed), _) => installed,
        (None, Some(_)) => return Err(StorageError::ClientWebApplication),
        (None, None) => return Err(StorageError::ClientMissingBlock),
    };
    if value.client_id.contains("YOUR_CLIENT") || value.client_secret.contains("YOUR_CLIENT") {
        return Err(StorageError::ClientPlaceholder);
    }
    if value.client_id.trim().is_empty() || value.client_secret.trim().is_empty() {
        return Err(StorageError::ClientEmpty);
    }
    Ok(OAuthClient {
        client_id: value.client_id,
        client_secret: value.client_secret,
    })
}

pub(super) fn embedded_client() -> Option<OAuthClient> {
    let id = option_env!("FEEDLESS_GOOGLE_CLIENT_ID")?;
    let secret = option_env!("FEEDLESS_GOOGLE_CLIENT_SECRET")?;
    if id.contains("YOUR_CLIENT") || secret.contains("YOUR_CLIENT") {
        return None;
    }
    Some(OAuthClient {
        client_id: id.to_owned(),
        client_secret: secret.to_owned(),
    })
}

struct ConfigFile {
    name: &'static str,
    kind: ConfigKind,
}

const CLIENT_CONFIG: ConfigFile = ConfigFile {
    name: "google_secret.json",
    kind: ConfigKind::OAuthClient,
};

const DISCORD_CONFIG: ConfigFile = ConfigFile {
    name: "discord_app_id.json",
    kind: ConfigKind::DiscordAppId,
};

#[cfg(debug_assertions)]
fn development_config(file: &ConfigFile) -> Option<PathBuf> {
    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join(file.name))
}

#[cfg(not(debug_assertions))]
fn development_config(_: &ConfigFile) -> Option<PathBuf> {
    None
}

fn discover_beside_executable<T>(
    file: &ConfigFile,
    executable: impl FnOnce() -> std::io::Result<PathBuf>,
    development: Option<&Path>,
    embedded: Option<Result<T>>,
    load: impl Fn(&Path) -> Result<Option<T>>,
) -> Result<Option<T>> {
    let executable = executable().map_err(|source| StorageError::ExecutablePath {
        kind: file.kind,
        source,
    })?;
    let runtime = executable
        .parent()
        .ok_or(StorageError::ExecutableDirectory { kind: file.kind })?
        .join(file.name);
    match load(&runtime)? {
        Some(value) => Ok(Some(value)),
        None => match embedded {
            Some(value) => value.map(Some),
            None => development.map(load).unwrap_or(Ok(None)),
        },
    }
}

pub(crate) fn discover_client() -> Result<Option<OAuthClient>> {
    load_client_from(
        std::env::current_exe,
        development_config(&CLIENT_CONFIG).as_deref(),
        embedded_client(),
    )
}

pub(super) fn load_client_from(
    executable: impl FnOnce() -> std::io::Result<PathBuf>,
    development: Option<&Path>,
    embedded: Option<OAuthClient>,
) -> Result<Option<OAuthClient>> {
    discover_beside_executable(
        &CLIENT_CONFIG,
        executable,
        development,
        embedded.map(Ok),
        load_client,
    )
}

pub(crate) fn load_client(path: &Path) -> Result<Option<OAuthClient>> {
    let input = match fs::read_to_string(path) {
        Ok(input) => input,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StorageError::ClientRead {
                path: path.to_path_buf(),
                source,
            })
        }
    };
    parse_client(&input)
        .map(Some)
        .map_err(|cause| StorageError::ClientParse {
            path: path.to_path_buf(),
            cause: Box::new(cause),
        })
}

pub(crate) fn discover_discord_app_id() -> Result<Option<String>> {
    load_discord_app_id_from(
        std::env::current_exe,
        development_config(&DISCORD_CONFIG).as_deref(),
        option_env!("FEEDLESS_DISCORD_APP_ID").map(str::to_owned),
    )
}

pub(super) fn load_discord_app_id_from(
    executable: impl FnOnce() -> std::io::Result<PathBuf>,
    development: Option<&Path>,
    embedded: Option<String>,
) -> Result<Option<String>> {
    discover_beside_executable(
        &DISCORD_CONFIG,
        executable,
        development,
        embedded.map(|raw| validate_discord_app_id(&raw)),
        load_discord_app_id,
    )
}

pub(crate) fn load_discord_app_id(path: &Path) -> Result<Option<String>> {
    let input = match fs::read_to_string(path) {
        Ok(input) => input,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(StorageError::DiscordAppIdRead),
    };
    parse_discord_app_id(&input).map(Some)
}

fn validate_discord_app_id(raw: &str) -> Result<String> {
    app_id::validate(raw).ok_or(StorageError::DiscordAppIdInvalid)
}

pub(super) fn parse_discord_app_id(input: &str) -> Result<String> {
    let value: serde_json::Value =
        serde_json::from_str(input).map_err(|_| StorageError::DiscordAppIdJson)?;
    let candidate = match &value {
        serde_json::Value::String(text) => Some(text.as_str()),
        serde_json::Value::Object(map) => map
            .get("client_id")
            .or_else(|| map.get("app_id"))
            .and_then(|value| value.as_str()),
        _ => None,
    }
    .ok_or(StorageError::DiscordAppIdMissing)?;
    validate_discord_app_id(candidate)
}
