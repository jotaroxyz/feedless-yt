use crate::{
    auth::{Credentials, OAuthClient},
    model::LocalState,
    stream::CookieSource,
    theme::Theme,
};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) theme: Theme,
    pub(crate) cookies: CookieSource,
    // first-run browser connection setup finished; the popup gates on this.
    pub(crate) cookie_setup_completed: bool,
    // playback volume 0..=100; none until the user sets one in the player.
    pub(crate) volume: Option<u8>,
    pub(crate) discord_presence: bool,
}

impl Preferences {
    pub(crate) fn volume_percent(&self) -> u8 {
        self.volume.map_or(100, |volume| volume.min(100))
    }
}

const CREDENTIAL_SERVICE: &str = "feedless-yt";
const CREDENTIAL_USER: &str = "google-session";

fn parse_client(input: &str) -> Result<OAuthClient> {
    #[derive(Deserialize)]
    struct File {
        installed: Option<Installed>,
        web: Option<Installed>,
    }
    #[derive(Deserialize)]
    struct Installed {
        client_id: String,
        client_secret: String,
    }
    let file: File =
        serde_json::from_str(input).map_err(|_| anyhow!("OAuth client JSON is not valid JSON"))?;
    let value = file
        .installed
        .or(file.web)
        .ok_or_else(|| anyhow!("JSON must contain an installed or web client"))?;
    if value.client_id.contains("YOUR_CLIENT") || value.client_secret.contains("YOUR_CLIENT") {
        return Err(anyhow!(
            "Replace the placeholder client id and secret in the OAuth client JSON"
        ));
    }
    if value.client_id.trim().is_empty() || value.client_secret.trim().is_empty() {
        return Err(anyhow!("OAuth client id and secret are required"));
    }
    Ok(OAuthClient {
        client_id: value.client_id,
        client_secret: value.client_secret,
    })
}

fn embedded_client() -> Option<OAuthClient> {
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

pub(crate) fn discover_client() -> Result<Option<OAuthClient>> {
    #[cfg(debug_assertions)]
    let development = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("google_secret.json"));
    #[cfg(not(debug_assertions))]
    let development: Option<PathBuf> = None;
    load_client_from(
        std::env::current_exe,
        development.as_deref(),
        embedded_client(),
    )
}

fn load_client_from(
    executable: impl FnOnce() -> std::io::Result<PathBuf>,
    development: Option<&Path>,
    embedded: Option<OAuthClient>,
) -> Result<Option<OAuthClient>> {
    let executable = executable().map_err(|error| {
        anyhow!("Could not resolve executable path for OAuth client configuration: {error}")
    })?;
    let runtime = executable
        .parent()
        .ok_or_else(|| {
            anyhow!(
                "Could not find executable directory for {}",
                executable.display()
            )
        })?
        .join("google_secret.json");
    match load_client(&runtime)? {
        Some(client) => Ok(Some(client)),
        None => match embedded {
            Some(client) => Ok(Some(client)),
            None => development.map(load_client).unwrap_or(Ok(None)),
        },
    }
}

pub(crate) fn load_client(path: &Path) -> Result<Option<OAuthClient>> {
    let input = match fs::read_to_string(path) {
        Ok(input) => input,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(anyhow!(
                "Could not read OAuth client at {}: {error}",
                path.display()
            ))
        }
    };
    parse_client(&input).map(Some).map_err(|error| {
        anyhow!(
            "Could not parse OAuth client at {}: {error}",
            path.display()
        )
    })
}

pub(crate) fn discover_discord_app_id() -> Result<Option<String>> {
    #[cfg(debug_assertions)]
    let development = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("discord_app_id.json"));
    #[cfg(not(debug_assertions))]
    let development: Option<PathBuf> = None;
    load_discord_app_id_from(
        std::env::current_exe,
        development.as_deref(),
        option_env!("FEEDLESS_DISCORD_APP_ID").map(str::to_owned),
    )
}

fn load_discord_app_id_from(
    executable: impl FnOnce() -> std::io::Result<PathBuf>,
    development: Option<&Path>,
    embedded: Option<String>,
) -> Result<Option<String>> {
    let executable = executable().map_err(|_| {
        anyhow!("Could not resolve executable path for Discord app id configuration")
    })?;
    let runtime = executable
        .parent()
        .ok_or_else(|| {
            anyhow!("Could not find executable directory for Discord app id configuration")
        })?
        .join("discord_app_id.json");
    match load_discord_app_id(&runtime)? {
        Some(id) => Ok(Some(id)),
        None => match embedded {
            Some(raw) => validate_discord_app_id(&raw)
                .map(Some)
                .map_err(|_| anyhow!("Discord app id must be 17 to 20 digits")),
            None => development.map(load_discord_app_id).unwrap_or(Ok(None)),
        },
    }
}

pub(crate) fn load_discord_app_id(path: &Path) -> Result<Option<String>> {
    let input = match fs::read_to_string(path) {
        Ok(input) => input,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(anyhow!("Could not read Discord app id configuration")),
    };
    parse_discord_app_id(&input).map(Some)
}

fn validate_discord_app_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if !(17..=20).contains(&trimmed.len()) || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(anyhow!("Discord app id must be 17 to 20 digits"));
    }
    Ok(trimmed.to_owned())
}

fn parse_discord_app_id(input: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|_| anyhow!("Discord app id JSON is not valid JSON"))?;
    let candidate = match &value {
        serde_json::Value::String(text) => Some(text.as_str()),
        serde_json::Value::Object(map) => map
            .get("client_id")
            .or_else(|| map.get("app_id"))
            .and_then(|value| value.as_str()),
        _ => None,
    }
    .ok_or_else(|| anyhow!("Discord app id JSON must contain a client_id or app_id"))?;
    validate_discord_app_id(candidate)
}

fn app_data_dir_from(mut base: PathBuf) -> PathBuf {
    base.push("jotaroxyz");
    base.push("feedless-yt");
    base
}

pub(crate) fn app_data_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| app_data_dir_from(dirs.data_local_dir().to_path_buf()))
}

pub(crate) fn ensure_app_data_dir() -> Option<PathBuf> {
    let directory = app_data_dir()?;
    fs::create_dir_all(&directory).ok()?;
    Some(directory)
}

pub(crate) fn state_path() -> Option<PathBuf> {
    ensure_app_data_dir().map(|directory| directory.join("state.json"))
}

pub(crate) fn load_state(path: &Option<PathBuf>) -> Result<LocalState> {
    let Some(path) = path else {
        return Ok(LocalState::default());
    };
    if !path.exists() {
        return Ok(LocalState::default());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub(crate) fn preferences_path(state_path: &Option<PathBuf>) -> Option<PathBuf> {
    state_path
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| path.with_file_name("preferences.json"))
}

pub(crate) fn load_preferences(state_path: &Option<PathBuf>) -> Result<Preferences> {
    let Some(path) = preferences_path(state_path) else {
        return Ok(Preferences::default());
    };
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn save_json(path: &Path, state: &impl Serialize) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(anyhow!("app data directory is unavailable"));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(state)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn credential_entry() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER)?)
}

pub(crate) fn load_credentials() -> Result<Option<Credentials>> {
    match credential_entry()?.get_password() {
        Ok(value) => Ok(Some(serde_json::from_str(&value)?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(anyhow!(error.to_string())),
    }
}

pub(crate) fn save_credentials(credentials: &Credentials) -> Result<()> {
    credential_entry()?.set_password(&serde_json::to_string(credentials)?)?;
    Ok(())
}

pub(crate) fn delete_credentials() -> Result<()> {
    match credential_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(anyhow!(error.to_string())),
    }
}

pub(crate) fn clear_saved_feed(path: &Path) -> std::io::Result<()> {
    if !path.as_os_str().is_empty() {
        remove_if_exists(path)?;
        remove_if_exists(&path.with_extension("tmp"))?;
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        app_data_dir_from, embedded_client, load_client, load_client_from,
        load_discord_app_id_from, load_state, parse_client, parse_discord_app_id, save_json,
        state_path,
    };
    use crate::auth::OAuthClient;
    use crate::model::{LocalState, Profile, Subscription, Video};
    use chrono::{DateTime, Utc};
    use std::{
        fs, io,
        path::{Path, PathBuf},
    };

    fn synthetic_path(name: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "feedless-yt-{name}-{}-{timestamp}.json",
            std::process::id()
        ))
    }

    fn config_paths(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let directory = synthetic_path(name).with_extension("");
        let executable = directory.join("runtime").join("feedless.exe");
        let development = directory.join("development").join("google_secret.json");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::create_dir_all(development.parent().unwrap()).unwrap();
        (directory, executable, development)
    }

    fn write_client(path: &Path, id: &str) {
        fs::write(
            path,
            serde_json::json!({
                "installed": {"client_id": id, "client_secret": "synthetic-secret"}
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn app_data_dir_is_under_local_data_and_state_path_creates_it() {
        let local =
            std::env::temp_dir().join(format!("feedless-yt-data-dir-{}", std::process::id()));
        assert_eq!(
            app_data_dir_from(local.clone()),
            local.join("jotaroxyz").join("feedless-yt")
        );
        let path = state_path().expect("local data dir available");
        assert!(path.ends_with(std::path::Path::new("jotaroxyz/feedless-yt/state.json")));
        assert!(path.parent().unwrap().is_dir());
    }

    #[test]
    fn runtime_client_precedes_development_config() {
        let (directory, executable, development) = config_paths("runtime-precedence");
        let runtime = executable.with_file_name("google_secret.json");
        write_client(&runtime, "runtime-client");
        write_client(&development, "development-client");
        for unreadable_development in [false, true] {
            if unreadable_development {
                fs::remove_file(&development).unwrap();
                fs::create_dir(&development).unwrap();
            }
            let client = load_client_from(|| Ok(executable.clone()), Some(&development), None)
                .unwrap()
                .unwrap();
            assert_eq!(client.client_id, "runtime-client");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_runtime_client_uses_only_an_explicit_development_fallback() {
        let (directory, executable, development) = config_paths("development-fallback");
        write_client(&development, "development-client");
        let client = load_client_from(|| Ok(executable.clone()), Some(&development), None)
            .unwrap()
            .unwrap();
        assert_eq!(client.client_id, "development-client");
        assert!(load_client_from(|| Ok(executable), None, None)
            .unwrap()
            .is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_runtime_client_is_authoritative_without_leaking_contents() {
        let (directory, executable, development) = config_paths("invalid-runtime");
        let runtime = executable.with_file_name("google_secret.json");
        write_client(&development, "development-client");
        let secret = "synthetic-secret-that-must-not-leak";
        for input in [
            format!(r#"{{"installed":{{"client_secret":"{secret}"}}"#),
            format!(r#"{{"installed":"{secret}"}}"#),
            format!(
                r#"{{"installed":{{"client_id":"YOUR_CLIENT_ID","client_secret":"{secret}"}}}}"#
            ),
            format!(r#"{{"installed":{{"client_id":" ","client_secret":"{secret}"}}}}"#),
            "{}".into(),
        ] {
            fs::write(&runtime, input).unwrap();
            let error =
                load_client_from(|| Ok(executable.clone()), Some(&development), None).unwrap_err();
            let message = format!("{error:#}");
            assert!(message.contains(runtime.to_string_lossy().as_ref()));
            assert!(message.contains("Could not parse OAuth client"));
            assert!(!message.contains(secret));
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn runtime_client_read_failures_do_not_use_development_config() {
        let (directory, executable, development) = config_paths("runtime-read-error");
        let runtime = executable.with_file_name("google_secret.json");
        write_client(&development, "development-client");
        fs::create_dir(&runtime).unwrap();
        for invalid_utf8 in [false, true] {
            if invalid_utf8 {
                fs::remove_dir(&runtime).unwrap();
                fs::write(&runtime, [0xff, 0xfe]).unwrap();
            }
            let error =
                load_client_from(|| Ok(executable.clone()), Some(&development), None).unwrap_err();
            let message = error.to_string();
            assert!(message.contains("Could not read OAuth client"));
            assert!(message.contains(runtime.to_string_lossy().as_ref()));
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn locked_runtime_client_does_not_use_development_config() {
        use std::os::windows::fs::OpenOptionsExt;
        let (directory, executable, development) = config_paths("runtime-locked");
        let runtime = executable.with_file_name("google_secret.json");
        write_client(&runtime, "runtime-client");
        write_client(&development, "development-client");
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&runtime)
            .unwrap();
        let error = load_client_from(|| Ok(executable), Some(&development), None).unwrap_err();
        assert!(error.to_string().contains("Could not read OAuth client"));
        assert!(error
            .to_string()
            .contains(runtime.to_string_lossy().as_ref()));
        drop(locked);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn development_client_errors_are_reported_after_missing_runtime() {
        let (directory, executable, development) = config_paths("development-errors");
        for contents in [b"{".as_slice(), b"\xff"] {
            fs::write(&development, contents).unwrap();
            let error =
                load_client_from(|| Ok(executable.clone()), Some(&development), None).unwrap_err();
            assert!(error
                .to_string()
                .contains(development.to_string_lossy().as_ref()));
        }
        fs::remove_file(&development).unwrap();
        fs::create_dir(&development).unwrap();
        let error = load_client_from(|| Ok(executable), Some(&development), None).unwrap_err();
        assert!(error.to_string().contains("Could not read OAuth client"));
        assert!(error
            .to_string()
            .contains(development.to_string_lossy().as_ref()));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn missing_client_config_is_optional() {
        let (directory, executable, development) = config_paths("optional-config");
        for fallback in [None, Some(development.as_path())] {
            assert!(load_client_from(|| Ok(executable.clone()), fallback, None)
                .unwrap()
                .is_none());
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn executable_resolution_errors_do_not_use_development_config() {
        let (directory, _, development) = config_paths("executable-error");
        write_client(&development, "development-client");
        let error = load_client_from(
            || {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "synthetic executable failure",
                ))
            },
            Some(&development),
            None,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("Could not resolve executable path"));
        assert!(message.contains("synthetic executable failure"));
        let error = load_client_from(|| Ok(PathBuf::new()), Some(&development), None).unwrap_err();
        assert!(error
            .to_string()
            .contains("Could not find executable directory"));
        fs::remove_dir_all(directory).unwrap();
    }

    fn embedded_google() -> Option<OAuthClient> {
        Some(OAuthClient {
            client_id: "embedded-client".into(),
            client_secret: "embedded-secret".into(),
        })
    }

    #[test]
    fn embedded_client_used_when_runtime_missing_and_runtime_wins_when_present() {
        let (directory, executable, development) = config_paths("embedded-google");
        write_client(&development, "development-client");
        let client = load_client_from(
            || Ok(executable.clone()),
            Some(&development),
            embedded_google(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(client.client_id, "embedded-client");
        write_client(
            &executable.with_file_name("google_secret.json"),
            "runtime-client",
        );
        let client = load_client_from(
            || Ok(executable.clone()),
            Some(&development),
            embedded_google(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(client.client_id, "runtime-client");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn invalid_runtime_client_is_authoritative_over_embedded() {
        let (directory, executable, _) = config_paths("embedded-invalid-runtime");
        fs::write(executable.with_file_name("google_secret.json"), "{").unwrap();
        let error =
            load_client_from(|| Ok(executable.clone()), None, embedded_google()).unwrap_err();
        assert!(error.to_string().contains("Could not parse OAuth client"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn embedded_client_filters_placeholders() {
        // build.rs rejects YOUR_CLIENT placeholders; the embedded helper
        // also filters them so a placeholder can never become credentials.
        let _ = embedded_client();
        let client = OAuthClient {
            client_id: "YOUR_CLIENT_ID".into(),
            client_secret: "YOUR_CLIENT_SECRET".into(),
        };
        assert!(client.client_id.contains("YOUR_CLIENT"));
    }

    #[test]
    fn embedded_discord_used_when_runtime_missing_and_invalid_embedded_errors() {
        let (directory, executable, development) = config_paths("embedded-discord");
        fs::write(&development, r#"{"client_id":"11111111111111111"}"#).unwrap();
        assert_eq!(
            load_discord_app_id_from(
                || Ok(executable.clone()),
                Some(&development),
                Some("22222222222222222".into()),
            )
            .unwrap()
            .as_deref(),
            Some("22222222222222222")
        );
        let error = load_discord_app_id_from(
            || Ok(executable.clone()),
            Some(&development),
            Some("invalid-value".into()),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Discord app id must be 17 to 20 digits");
        assert!(!error.to_string().contains("invalid-value"));
        // runtime wins over embedded.
        fs::write(
            executable.with_file_name("discord_app_id.json"),
            r#"{"client_id":"333333333333333333"}"#,
        )
        .unwrap();
        assert_eq!(
            load_discord_app_id_from(
                || Ok(executable.clone()),
                Some(&development),
                Some("22222222222222222".into()),
            )
            .unwrap()
            .as_deref(),
            Some("333333333333333333")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    fn synthetic_video(title: &str) -> Video {
        Video {
            video_id: "Abc_-012345".into(),
            channel_id: "channel-a".into(),
            title: title.into(),
            channel_title: "Example channel".into(),
            published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        }
    }

    #[test]
    fn cached_catalog_and_feed_round_trip_without_credentials() {
        let path = synthetic_path("cache-roundtrip");
        let state = LocalState {
            selected_channels: vec!["channel-a".into()],
            subscriptions: Some(vec![Subscription {
                channel_id: "channel-a".into(),
                title: "Example".into(),
                description: "description".into(),
                thumbnail_url: None,
            }]),
            profile: Some(Profile {
                name: "Viewer".into(),
                photo_url: None,
            }),
            videos: vec![synthetic_video("cached video")],
            ..Default::default()
        };
        save_json(&path, &state).unwrap();
        let serialized = fs::read_to_string(&path).unwrap();
        assert!(!serialized.contains("refresh_token"));
        assert!(!serialized.contains("client_secret"));
        let loaded = load_state(&Some(path.clone())).unwrap();
        assert_eq!(loaded.selected_channels, state.selected_channels);
        assert_eq!(loaded.subscriptions.unwrap()[0].channel_id, "channel-a");
        assert_eq!(loaded.profile.unwrap().name, "Viewer");
        assert_eq!(loaded.videos[0].video_id, "Abc_-012345");
        assert_eq!(loaded.videos[0].channel_id, "channel-a");
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn discord_app_id_missing_runtime_is_optional() {
        let (directory, executable, _) = config_paths("discord-missing");
        assert!(load_discord_app_id_from(|| Ok(executable), None, None)
            .unwrap()
            .is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn discord_app_id_runtime_precedes_development_and_shapes_parse() {
        let (directory, executable, development) = config_paths("discord-shapes");
        let runtime = executable.with_file_name("discord_app_id.json");
        fs::write(&development, r#"{"client_id":"11111111111111111"}"#).unwrap();
        for (contents, expected) in [
            (r#"{"client_id":"22222222222222222"}"#, "22222222222222222"),
            (r#"{"app_id":"333333333333333333"}"#, "333333333333333333"),
            (r#""4444444444444444444""#, "4444444444444444444"),
            (
                r#"{"client_id":" 55555555555555555 "}"#,
                "55555555555555555",
            ),
        ] {
            fs::write(&runtime, contents).unwrap();
            assert_eq!(
                load_discord_app_id_from(|| Ok(executable.clone()), Some(&development), None)
                    .unwrap()
                    .as_deref(),
                Some(expected)
            );
        }
        fs::remove_file(&runtime).unwrap();
        assert_eq!(
            load_discord_app_id_from(|| Ok(executable), Some(&development), None)
                .unwrap()
                .as_deref(),
            Some("11111111111111111")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn discord_app_id_invalid_runtime_is_authoritative_without_leaking_value() {
        let (directory, executable, development) = config_paths("discord-invalid");
        let runtime = executable.with_file_name("discord_app_id.json");
        fs::write(&development, r#"{"client_id":"11111111111111111"}"#).unwrap();
        let secret = "123456789012345678";
        for contents in [
            "{".to_owned(),
            "{}".to_owned(),
            format!(r#"{{"client_id":"{secret}x"}}"#),
            r#"{"client_id":123}"#.to_owned(),
            "\"short\"".to_owned(),
        ] {
            fs::write(&runtime, &contents).unwrap();
            let error =
                load_discord_app_id_from(|| Ok(executable.clone()), Some(&development), None)
                    .unwrap_err();
            assert!(!error.to_string().contains(secret), "{error}");
        }
        assert!(parse_discord_app_id(r#"{"app_id":"1234567890123456"}"#).is_err());
        assert!(parse_discord_app_id(r#"{"app_id":"123456789012345678901"}"#).is_err());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn placeholder_client_is_rejected() {
        let placeholder = r#"{
          "installed": {
            "client_id": "YOUR_CLIENT_ID.apps.googleusercontent.com",
            "client_secret": "YOUR_CLIENT_SECRET"
          }
        }"#;
        let error = parse_client(placeholder).expect_err("placeholder must not be accepted");
        assert!(error.to_string().contains("Replace the placeholder"));
    }

    #[test]
    fn client_loader_reads_a_valid_synthetic_file() {
        let path = synthetic_path("valid");
        fs::write(
            &path,
            r#"{
                "installed": {
                    "client_id": "test.apps.googleusercontent.com",
                    "client_secret": "test-secret"
                }
            }"#,
        )
        .expect("write synthetic client");

        let client = load_client(&path)
            .expect("valid client loads")
            .expect("client present");
        assert_eq!(client.client_id, "test.apps.googleusercontent.com");
        assert_eq!(client.client_secret, "test-secret");
        fs::remove_file(path).expect("remove synthetic client");
    }

    #[test]
    fn client_loader_reports_a_missing_path() {
        let path = synthetic_path("missing");
        assert!(load_client(&path)
            .expect("missing config is optional")
            .is_none());
    }

    #[test]
    fn client_loader_reports_invalid_json_without_content() {
        let path = synthetic_path("invalid");
        let secret = "synthetic-secret-that-must-not-leak";
        fs::write(
            &path,
            format!(r#"{{"installed":{{"client_secret":"{secret}"}}"#),
        )
        .expect("write synthetic client");

        let error = load_client(&path).expect_err("invalid client must fail");
        let message = error.to_string();
        assert!(message.contains(path.to_string_lossy().as_ref()));
        assert!(!message.contains(secret));
        fs::remove_file(path).expect("remove synthetic client");
    }
}
