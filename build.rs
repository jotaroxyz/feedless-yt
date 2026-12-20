use std::collections::BTreeMap;

mod app_id {
    include!("src/platform/app_id.rs");
}

const SECRET_KEYS: [&str; 3] = [
    "FEEDLESS_GOOGLE_CLIENT_ID",
    "FEEDLESS_GOOGLE_CLIENT_SECRET",
    "FEEDLESS_DISCORD_APP_ID",
];

fn parse_env_file(path: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let Ok(contents) = std::fs::read_to_string(path) else {
        return values;
    };
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let mut value = value.trim();
        if value.len() >= 2 {
            let bytes = value.as_bytes();
            if bytes[0] == bytes[value.len() - 1] && matches!(bytes[0], b'"' | b'\'') {
                value = &value[1..value.len() - 1];
            }
        }
        if SECRET_KEYS.contains(&key) {
            let value = value.trim().to_owned();
            if !value.is_empty() {
                values.insert(key.to_owned(), value);
            }
        }
    }
    values
}

fn resolve_secrets() -> BTreeMap<String, String> {
    let file_values = parse_env_file(".env");
    let mut resolved = BTreeMap::new();
    for key in SECRET_KEYS {
        let from_env = std::env::var(key)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if let Some(value) = from_env.or_else(|| file_values.get(key).cloned()) {
            resolved.insert(key.to_owned(), value);
        }
    }
    resolved
}

fn validate_secrets(secrets: &BTreeMap<String, String>) {
    if let Some(discord) = secrets.get("FEEDLESS_DISCORD_APP_ID") {
        if app_id::validate(discord).is_none() {
            panic!("FEEDLESS_DISCORD_APP_ID must be 17 to 20 ASCII digits");
        }
    }
    let google_id = secrets.get("FEEDLESS_GOOGLE_CLIENT_ID");
    let google_secret = secrets.get("FEEDLESS_GOOGLE_CLIENT_SECRET");
    match (google_id, google_secret) {
        (Some(_), None) => panic!(
            "FEEDLESS_GOOGLE_CLIENT_SECRET is required when FEEDLESS_GOOGLE_CLIENT_ID is set"
        ),
        (None, Some(_)) => panic!(
            "FEEDLESS_GOOGLE_CLIENT_ID is required when FEEDLESS_GOOGLE_CLIENT_SECRET is set"
        ),
        (Some(id), Some(secret)) => {
            if id.contains("YOUR_CLIENT") || secret.contains("YOUR_CLIENT") {
                panic!("replace the YOUR_CLIENT placeholder in the Google OAuth secrets");
            }
        }
        (None, None) => {}
    }
}

fn write_version_header() -> std::path::PathBuf {
    let numeric: Vec<String> = [
        "CARGO_PKG_VERSION_MAJOR",
        "CARGO_PKG_VERSION_MINOR",
        "CARGO_PKG_VERSION_PATCH",
    ]
    .iter()
    .map(|key| std::env::var(key).expect("cargo sets package version components"))
    .collect();
    let text = std::env::var("CARGO_PKG_VERSION").expect("cargo sets package version");
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(
        out_dir.join("version.h"),
        format!(
            "#define FEEDLESS_VERSION {},0\n#define FEEDLESS_VERSION_TEXT \"{text}\"\n",
            numeric.join(",")
        ),
    )
    .expect("write Windows version header");
    out_dir
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=src/platform/app_id.rs");
    println!("cargo:rerun-if-changed=.env");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    for key in SECRET_KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let secrets = resolve_secrets();
    validate_secrets(&secrets);
    for (key, value) in &secrets {
        println!("cargo:rustc-env={key}={value}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = write_version_header();
        embed_resource::compile(
            "assets/icon.rc",
            embed_resource::ParamsIncludeDirs([out_dir]),
        )
        .manifest_required()
        .expect("compile Windows icon resources");
    }
}
