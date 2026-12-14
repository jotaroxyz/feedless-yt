use super::app_data::{app_data_dir_from, APP_DATA_DIR_NAME, APP_DATA_VENDOR};
use super::config::{
    embedded_client, load_client_from, load_discord_app_id_from, parse_client, parse_discord_app_id,
};
use super::*;
use crate::app::text;
use crate::data::model::{LocalState, Profile, Subscription, Video};
use crate::feed::auth::OAuthClient;
use chrono::{DateTime, Utc};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn text_of(error: &super::StorageError) -> String {
    text::storage(error)
}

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
    let local = std::env::temp_dir().join(format!("feedless-yt-data-dir-{}", std::process::id()));
    assert_eq!(
        app_data_dir_from(local.clone()),
        local.join(APP_DATA_VENDOR).join(APP_DATA_DIR_NAME)
    );
    let path = state_path().expect("local data dir available");
    let relative = Path::new(APP_DATA_VENDOR)
        .join(APP_DATA_DIR_NAME)
        .join("state.json");
    assert!(path.ends_with(relative));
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
        format!(r#"{{"installed":{{"client_id":"YOUR_CLIENT_ID","client_secret":"{secret}"}}}}"#),
        format!(r#"{{"installed":{{"client_id":" ","client_secret":"{secret}"}}}}"#),
        "{}".into(),
    ] {
        fs::write(&runtime, input).unwrap();
        let error =
            load_client_from(|| Ok(executable.clone()), Some(&development), None).unwrap_err();
        let message = text_of(&error);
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
        let message = text_of(&error);
        assert!(message.contains("Could not read OAuth client"));
        assert!(message.contains(runtime.to_string_lossy().as_ref()));
    }
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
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
    assert!(text_of(&error).contains("Could not read OAuth client"));
    assert!(text_of(&error).contains(runtime.to_string_lossy().as_ref()));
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
        assert!(text_of(&error).contains(development.to_string_lossy().as_ref()));
    }
    fs::remove_file(&development).unwrap();
    fs::create_dir(&development).unwrap();
    let error = load_client_from(|| Ok(executable), Some(&development), None).unwrap_err();
    assert!(text_of(&error).contains("Could not read OAuth client"));
    assert!(text_of(&error).contains(development.to_string_lossy().as_ref()));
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
    let message = text_of(&error);
    assert!(message.contains("Could not resolve executable path"));
    assert!(message.contains("synthetic executable failure"));
    let error = load_client_from(|| Ok(PathBuf::new()), Some(&development), None).unwrap_err();
    assert!(text_of(&error).contains("Could not find executable directory"));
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
    let error = load_client_from(|| Ok(executable.clone()), None, embedded_google()).unwrap_err();
    assert!(text_of(&error).contains("Could not parse OAuth client"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn embedded_client_filters_placeholders() {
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
    assert_eq!(text_of(&error), "Discord app id must be 17 to 20 digits");
    assert!(!text_of(&error).contains("invalid-value"));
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
        let error = load_discord_app_id_from(|| Ok(executable.clone()), Some(&development), None)
            .unwrap_err();
        assert!(!text_of(&error).contains(secret), "{}", text_of(&error));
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
    assert!(text_of(&error).contains("Replace the placeholder"));
}

#[test]
fn web_oauth_client_is_rejected_with_desktop_client_copy() {
    let copy =
        "That OAuth client is a web application. Create a desktop OAuth client and try again.";
    for input in [
        r#"{
          "web": {
            "client_id": "test.apps.googleusercontent.com",
            "client_secret": "test-secret"
          }
        }"#,
        r#"{"web": {"client_id": "test.apps.googleusercontent.com"}}"#,
    ] {
        let error = parse_client(input).expect_err("web client must not be accepted");
        assert_eq!(text_of(&error), copy);
    }
    let both = r#"{
          "installed": {"client_id": "installed-id", "client_secret": "installed-secret"},
          "web": {"client_id": "web-id", "client_secret": "web-secret"}
        }"#;
    assert_eq!(
        parse_client(both).expect("installed block wins").client_id,
        "installed-id"
    );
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
    let message = text_of(&error);
    assert!(message.contains(path.to_string_lossy().as_ref()));
    assert!(!message.contains(secret));
    fs::remove_file(path).expect("remove synthetic client");
}
