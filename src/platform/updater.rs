use std::{
    cmp::Ordering,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
    time::Duration,
};

use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::{blocking::Client, redirect::Policy, StatusCode};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::platform::private::{protect_directory, random_token, ProtectError};

const APP_ID: &str = "{6240905C-58DF-4385-81AF-6B77390B8105}";
const EXE_NAME: &str = "feedless-yt.exe";
const API_URL: &str = "https://api.github.com/repos/jotaroxyz/feedless-yt/releases/latest";
const DOWNLOAD_BASE: &str = "https://github.com/jotaroxyz/feedless-yt/releases/download";
const ASSET_HOSTS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const MAX_INSTALLER_SIZE: u64 = 256 * 1024 * 1024;
const MAX_METADATA_SIZE: u64 = 2 * 1024 * 1024;
const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const STAGING_PREFIX: &str = "feedless-update-";
const STAGED_INSTALLER: &str = "FeedlessSetup.exe";
const UPDATER_SCRIPT: &str = include_str!("updater.ps1");

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub(crate) version: Version,
    size: u64,
    sha256: [u8; 32],
    install_dir: PathBuf,
}

#[cfg(test)]
pub(crate) fn test_release(version: &str) -> Release {
    Release {
        version: Version::parse(version).expect("version"),
        size: 3,
        sha256: [0; 32],
        install_dir: PathBuf::from(r"C:\Feedless"),
    }
}

#[derive(Debug)]
pub(crate) struct StagedUpdate {
    installer: PathBuf,
    install_dir: PathBuf,
    staging: PathBuf,
    cleanup: bool,
}

impl StagedUpdate {
    pub(crate) fn launch(mut self) -> Result<()> {
        if !self.installer.is_file() {
            bail!("update staging was missing");
        }
        let powershell = powershell_path()?;
        let mut command = Command::new(powershell);
        command
            .arg("-NoLogo")
            .arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-WindowStyle")
            .arg("Hidden")
            .arg("-EncodedCommand")
            .arg(encoded_script())
            .env("FEEDLESS_UPDATE_WAIT_PID", std::process::id().to_string())
            .env("FEEDLESS_UPDATE_INSTALLER", &self.installer)
            .env("FEEDLESS_UPDATE_INSTALL_DIR", &self.install_dir)
            .env("FEEDLESS_UPDATE_STAGING_DIR", &self.staging)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{
                CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
            };
            command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }
        command
            .spawn()
            .map_err(|_| anyhow!("update handoff could not be started"))?;
        self.cleanup = false;
        Ok(())
    }
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if self.cleanup {
            remove_staging(&self.staging);
        }
    }
}

fn encoded_script() -> String {
    let bytes: Vec<u8> = UPDATER_SCRIPT
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    STANDARD.encode(bytes)
}

fn protect_error(error: ProtectError) -> anyhow::Error {
    match error {
        ProtectError::Cancelled => anyhow!("update cancelled"),
        ProtectError::Permissions { .. } => anyhow!("update staging could not be secured"),
    }
}

fn remove_staging(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(AtomicOrdering::Acquire)
}

fn user_agent() -> String {
    format!("feedless-yt/{}", env!("CARGO_PKG_VERSION"))
}

pub(crate) fn check() -> Result<Option<Release>> {
    let Some(install_dir) = installed_dir()? else {
        return Ok(None);
    };
    let current =
        Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| anyhow!("update version invalid"))?;
    let body = fetch_latest_release()?;
    parse_release(&body, &current, &install_dir)
}

fn installed_dir() -> Result<Option<PathBuf>> {
    use winreg::{
        enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_64KEY},
        RegKey,
    };
    let uninstall_key =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{APP_ID}_is1");
    let key = match RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(uninstall_key.as_str(), KEY_READ | KEY_WOW64_64KEY)
    {
        Ok(key) => key,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => bail!("update installation could not be detected"),
    };
    let location: String = match key.get_value("InstallLocation") {
        Ok(location) => location,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => bail!("update installation could not be detected"),
    };
    let location = location.trim();
    if location.is_empty() {
        return Ok(None);
    }
    let install_dir = PathBuf::from(location.trim_end_matches(['\\', '/']));
    if !install_dir.is_absolute() {
        return Ok(None);
    }
    let current = std::env::current_exe()
        .map_err(|_| anyhow!("update installation could not be detected"))?;
    let Ok(current) = fs::canonicalize(current) else {
        return Ok(None);
    };
    let Ok(expected) = fs::canonicalize(install_dir.join(EXE_NAME)) else {
        return Ok(None);
    };
    if current != expected {
        return Ok(None);
    }
    Ok(Some(install_dir))
}

fn fetch_latest_release() -> Result<Vec<u8>> {
    let client = Client::builder()
        .user_agent(user_agent())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(API_TIMEOUT)
        .redirect(Policy::none())
        .build()
        .map_err(|_| anyhow!("update check could not start"))?;
    let response = client
        .get(API_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .map_err(|_| anyhow!("update check failed"))?;
    if response.status() != StatusCode::OK {
        bail!("update check failed");
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_METADATA_SIZE)
    {
        bail!("update release metadata invalid");
    }
    let mut body = Vec::new();
    response
        .take(MAX_METADATA_SIZE + 1)
        .read_to_end(&mut body)
        .map_err(|_| anyhow!("update check failed"))?;
    if body.len() as u64 > MAX_METADATA_SIZE {
        bail!("update release metadata invalid");
    }
    Ok(body)
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn parse_release(body: &[u8], current: &Version, install_dir: &Path) -> Result<Option<Release>> {
    let release: ApiRelease =
        serde_json::from_slice(body).map_err(|_| anyhow!("update release metadata invalid"))?;
    let Some(tag) = release.tag_name.strip_prefix('v') else {
        bail!("update release tag invalid");
    };
    let version = Version::parse(tag).map_err(|_| anyhow!("update release version invalid"))?;
    if !version.pre.is_empty() {
        bail!("update release not stable");
    }
    if version.cmp_precedence(current) != Ordering::Greater {
        return Ok(None);
    }
    let asset_name = format!("FeedlessSetup-{version}.exe");
    let expected_url = download_url(&version);
    let mut matches = release
        .assets
        .iter()
        .filter(|asset| asset.name == asset_name);
    let Some(asset) = matches.next() else {
        bail!("update release asset missing");
    };
    if matches.next().is_some() {
        bail!("update release asset ambiguous");
    }
    if asset.size == 0 || asset.size > MAX_INSTALLER_SIZE {
        bail!("update release asset size invalid");
    }
    let Some(sha256) = asset.digest.as_deref().and_then(parse_sha256) else {
        bail!("update release asset digest invalid");
    };
    if asset.browser_download_url != expected_url {
        bail!("update release asset location invalid");
    }
    Ok(Some(Release {
        version,
        size: asset.size,
        sha256,
        install_dir: install_dir.to_path_buf(),
    }))
}

fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let hex = text.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let mut digest = [0_u8; 32];
    for (index, pair) in hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        digest[index] = (hex_value(pair[0])? << 4) | hex_value(pair[1])?;
    }
    Some(digest)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct ExpectedInstaller {
    size: u64,
    sha256: [u8; 32],
}

fn download_url(version: &Version) -> String {
    format!("{DOWNLOAD_BASE}/v{version}/FeedlessSetup-{version}.exe")
}

fn download_client() -> Result<Client> {
    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() > 5 {
            return attempt.error("too many update redirects");
        }
        let next = attempt.url();
        if next.scheme() != "https"
            || !next.username().is_empty()
            || next.password().is_some()
            || !matches!(next.port(), None | Some(443))
        {
            return attempt.error("insecure update redirect");
        }
        let Some(host) = next.host_str() else {
            return attempt.error("invalid update redirect");
        };
        if !ASSET_HOSTS.contains(&host) {
            return attempt.error("unexpected update redirect host");
        }
        attempt.follow()
    });
    Client::builder()
        .user_agent(user_agent())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(policy)
        .build()
        .map_err(|_| anyhow!("update download could not start"))
}

fn create_staging(install_dir: &Path, cancel: &AtomicBool) -> Result<StagedUpdate> {
    if cancelled(cancel) {
        bail!("update cancelled");
    }
    let staging = std::env::temp_dir().join(format!("{STAGING_PREFIX}{}", random_token()));
    fs::create_dir(&staging).map_err(|_| anyhow!("update staging could not be created"))?;
    let update = StagedUpdate {
        installer: staging.join(STAGED_INSTALLER),
        install_dir: install_dir.to_path_buf(),
        staging,
        cleanup: true,
    };
    protect_directory(&update.staging, Some(cancel)).map_err(protect_error)?;
    Ok(update)
}

pub(crate) fn download(release: &Release, cancel: &AtomicBool) -> Result<StagedUpdate> {
    if cancelled(cancel) {
        bail!("update cancelled");
    }
    let expected_url = download_url(&release.version);
    let expected = ExpectedInstaller {
        size: release.size,
        sha256: release.sha256,
    };
    let client = download_client()?;
    let update = create_staging(&release.install_dir, cancel)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&update.installer)
        .map_err(|_| anyhow!("update staging could not be prepared"))?;
    let mut response = client
        .get(&expected_url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .map_err(|_| anyhow!("update download failed"))?;
    if response.status() != StatusCode::OK {
        bail!("update download failed");
    }
    if response
        .content_length()
        .is_some_and(|length| length != expected.size)
    {
        bail!("update download invalid");
    }
    stream_installer(&mut response, &mut file, expected, cancel)?;
    file.sync_all()
        .map_err(|_| anyhow!("update download could not be saved"))?;
    drop(file);
    if cancelled(cancel) {
        bail!("update cancelled");
    }
    Ok(update)
}

fn stream_installer<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    expected: ExpectedInstaller,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut hasher = Sha256::new();
    let mut written = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancelled(cancel) {
            bail!("update cancelled");
        }
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => bail!("update download failed"),
        };
        if count == 0 {
            break;
        }
        written = written
            .checked_add(count as u64)
            .ok_or_else(|| anyhow!("update download invalid"))?;
        if written > expected.size {
            bail!("update download invalid");
        }
        writer
            .write_all(&buffer[..count])
            .map_err(|_| anyhow!("update download could not be saved"))?;
        hasher.update(&buffer[..count]);
    }
    if cancelled(cancel) {
        bail!("update cancelled");
    }
    if written != expected.size {
        bail!("update download invalid");
    }
    let digest: [u8; 32] = hasher.finalize().into();
    if digest != expected.sha256 {
        bail!("update download failed verification");
    }
    Ok(())
}

fn powershell_path() -> Result<PathBuf> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = [0_u16; 1024];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        bail!("update handoff could not be started");
    }
    let directory = PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize]));
    let path = directory
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !path.is_file() {
        bail!("update handoff could not be started");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::Cursor;

    const ABC_SHA256: &str =
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn asset(version: &str) -> Value {
        json!({
            "name": format!("FeedlessSetup-{version}.exe"),
            "size": 3,
            "digest": ABC_SHA256,
            "browser_download_url": format!(
                "https://github.com/jotaroxyz/feedless-yt/releases/download/v{version}/FeedlessSetup-{version}.exe"
            ),
        })
    }

    fn release_bytes(tag: &str, assets: Value) -> Vec<u8> {
        json!({"tag_name": tag, "assets": assets})
            .to_string()
            .into_bytes()
    }

    fn parse(tag: &str, assets: Value) -> Result<Option<Release>> {
        let current = Version::parse("1.10.0").unwrap();
        parse_release(
            &release_bytes(tag, assets),
            &current,
            Path::new(r"C:\Feedless"),
        )
    }

    #[test]
    fn release_requires_stable_v_semver_and_higher_precedence() {
        assert!(parse("v1.9.0", json!([])).unwrap().is_none());
        assert!(parse("v1.10.0", json!([])).unwrap().is_none());
        assert!(parse("v1.10.0+meta", json!([])).unwrap().is_none());
        let release = parse("v1.10.1", json!([asset("1.10.1")])).unwrap().unwrap();
        assert_eq!(release.version, Version::parse("1.10.1").unwrap());
        assert_eq!(release.size, 3);
        assert_eq!(release.sha256, parse_sha256(ABC_SHA256).unwrap());
        assert_eq!(release.install_dir, Path::new(r"C:\Feedless"));

        assert!(parse("1.11.0", json!([asset("1.11.0")])).is_err());
        assert!(parse("v1.11", json!([asset("1.11")])).is_err());
        assert!(parse("v1.11.0-alpha.1", json!([asset("1.11.0-alpha.1")])).is_err());
    }

    #[test]
    fn release_asset_must_match_exactly_and_be_bounded() {
        assert!(parse("v1.10.1", json!([])).is_err());
        assert!(parse("v1.10.1", json!([asset("1.10.0")])).is_err());
        assert!(parse("v1.10.1", json!([asset("1.10.1"), asset("1.10.1")])).is_err());

        let mut zero = asset("1.10.1");
        zero["size"] = json!(0);
        assert!(parse("v1.10.1", json!([zero])).is_err());

        let mut huge = asset("1.10.1");
        huge["size"] = json!(MAX_INSTALLER_SIZE + 1);
        assert!(parse("v1.10.1", json!([huge])).is_err());

        for digest in [
            json!(null),
            json!("sha1:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            json!("sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad00"),
            json!("sha256:za7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        ] {
            let mut invalid = asset("1.10.1");
            invalid["digest"] = digest;
            assert!(parse("v1.10.1", json!([invalid])).is_err());
        }

        for url in [
            "http://github.com/jotaroxyz/feedless-yt/releases/download/v1.10.1/FeedlessSetup-1.10.1.exe",
            "https://github.com/other/feedless-yt/releases/download/v1.10.1/FeedlessSetup-1.10.1.exe",
            "https://github.com/jotaroxyz/feedless-yt/releases/download/v1.10.0/FeedlessSetup-1.10.1.exe",
            "https://github.com/jotaroxyz/feedless-yt/releases/download/v1.10.1/FeedlessSetup-1.10.1.exe?x=1",
        ] {
            let mut invalid = asset("1.10.1");
            invalid["browser_download_url"] = json!(url);
            assert!(parse("v1.10.1", json!([invalid])).is_err());
        }
    }

    #[test]
    fn installer_stream_verifies_size_and_digest() {
        let expected = ExpectedInstaller {
            size: 3,
            sha256: parse_sha256(ABC_SHA256).unwrap(),
        };
        let cancel = AtomicBool::new(false);
        let mut output = Vec::new();
        stream_installer(&mut Cursor::new(b"abc"), &mut output, expected, &cancel).unwrap();
        assert_eq!(output, b"abc");

        let mut output = Vec::new();
        assert!(
            stream_installer(&mut Cursor::new(b"abd"), &mut output, expected, &cancel).is_err()
        );

        let mut output = Vec::new();
        assert!(stream_installer(&mut Cursor::new(b"ab"), &mut output, expected, &cancel).is_err());

        let mut output = Vec::new();
        assert!(
            stream_installer(&mut Cursor::new(b"abcd"), &mut output, expected, &cancel).is_err()
        );

        let cancelled = AtomicBool::new(true);
        let mut output = Vec::new();
        assert!(
            stream_installer(&mut Cursor::new(b"abc"), &mut output, expected, &cancelled).is_err()
        );
    }

    #[test]
    fn digest_is_strict() {
        assert!(parse_sha256(ABC_SHA256).is_some());
        assert!(parse_sha256(&ABC_SHA256.to_uppercase().replace("SHA256:", "sha256:")).is_some());
        assert!(parse_sha256("sha256:").is_none());
        assert!(parse_sha256(
            "SHA256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .is_none());
    }
}
