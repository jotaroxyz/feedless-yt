#[cfg(windows)]
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[cfg(windows)]
use crate::platform::private::protect_directory;

#[cfg(windows)]
use super::{
    discovery::connector_directory,
    framing::tick,
    protocol::{HOST_NAME, ORIGIN},
    CookieError,
};

#[cfg(windows)]
pub(super) struct Installation {
    manifest: PathBuf,
}

#[cfg(windows)]
pub(super) fn install(cancel: &AtomicBool) -> Result<Installation, CookieError> {
    let directory = connector_directory()?;
    fs::create_dir_all(&directory).map_err(|_| CookieError::CreateDirectory)?;
    protect_directory(&directory, Some(cancel))?;
    let extension = directory.join("extension");
    fs::create_dir_all(&extension).map_err(|_| CookieError::CreateExtensionFolder)?;
    for (path, contents) in [
        (
            extension.join("manifest.json"),
            include_str!("../../../browser-connector/manifest.json"),
        ),
        (
            extension.join("worker.js"),
            include_str!("../../../browser-connector/worker.js"),
        ),
        (
            directory.join("README.md"),
            include_str!("../../../browser-connector/README.md"),
        ),
    ] {
        tick(cancel, Instant::now() + Duration::from_secs(5))
            .map_err(|_| CookieError::Cancelled)?;
        fs::write(path, contents).map_err(|_| CookieError::InstallFiles)?;
    }
    let host_manifest = directory.join("host.json");
    let executable = std::env::current_exe().map_err(|_| CookieError::Executable)?;
    fs::write(
        &host_manifest,
        serde_json::to_vec_pretty(&serde_json::json!({
            "name": HOST_NAME,
            "description": "Feedless YouTube cookies",
            "path": executable,
            "type": "stdio",
            "allowed_origins": [ORIGIN],
        }))
        .map_err(|_| CookieError::HostManifest)?,
    )
    .map_err(|_| CookieError::HostManifest)?;
    for browser in [
        r"HKCU\Software\Microsoft\Edge",
        r"HKCU\Software\Google\Chrome",
    ] {
        let mut command = crate::playback::stream::system_command("reg.exe")?;
        command
            .args([
                "add",
                &format!(r"{browser}\NativeMessagingHosts\{HOST_NAME}"),
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
            ])
            .arg(&host_manifest)
            .arg("/f");
        crate::playback::stream::run_system_command(&mut command, cancel)?;
    }
    Ok(Installation {
        manifest: extension.join("manifest.json"),
    })
}

#[cfg(windows)]
pub(crate) fn install_and_open(cancel: &AtomicBool) -> Result<(), CookieError> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let installation = install(cancel)?;
    // shell applications outlive setup; Windows needs no child reaper.
    #[allow(clippy::zombie_processes)]
    let launch = |command: &mut Command| -> Result<(), CookieError> {
        if cancel.load(Ordering::Acquire) {
            return Err(CookieError::Cancelled);
        }
        command
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| CookieError::ExplorerLaunch)?;
        Ok(())
    };
    let root = std::env::var_os("SystemRoot").ok_or(CookieError::Explorer)?;
    launch(
        Command::new(PathBuf::from(root).join("explorer.exe"))
            .arg(format!("/select,{}", installation.manifest.display())),
    )?;
    let mut extensions = crate::playback::stream::system_command("rundll32.exe")?;
    let _ = launch(extensions.args([
        "url.dll,FileProtocolHandler",
        "microsoft-edge:edge://extensions",
    ]));
    Ok(())
}
