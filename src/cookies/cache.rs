use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Result};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};

use crate::{
    cookies::netscape,
    platform::{
        logging,
        private::{protect_directory, random_token},
    },
};

const FILE_NAME: &str = "youtube-cookies.dpapi";
const MAGIC: &[u8; 8] = b"FYTCOOK1";
const MAX_AGE: u64 = 7 * 24 * 60 * 60;
const CLOCK_SKEW: u64 = 5 * 60;
pub(crate) const COOKIE_LIMIT: usize = 512 * 1024;
const PLAINTEXT_LIMIT: usize = COOKIE_LIMIT + 16;
const CIPHERTEXT_LIMIT: usize = PLAINTEXT_LIMIT + 64 * 1024;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn session_path() -> Option<PathBuf> {
    Some(super::session::directory().ok()?.join(FILE_NAME))
}

fn validate_cookies(bytes: &[u8], now: u64) -> bool {
    netscape::validate(bytes, netscape::Policy::snapshot(now, COOKIE_LIMIT))
}

fn validate_plaintext(plaintext: &[u8], now: u64) -> Option<&[u8]> {
    if plaintext.len() < 16 || plaintext.len() > PLAINTEXT_LIMIT || &plaintext[..8] != MAGIC {
        return None;
    }
    let captured_at = u64::from_be_bytes(plaintext[8..16].try_into().ok()?);
    if captured_at > now.saturating_add(CLOCK_SKEW) || now.saturating_sub(captured_at) > MAX_AGE {
        return None;
    }
    let cookies = &plaintext[16..];
    validate_cookies(cookies, now).then_some(cookies)
}

fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>> {
    let (input_limit, output_limit) = if protect {
        (PLAINTEXT_LIMIT, CIPHERTEXT_LIMIT)
    } else {
        (CIPHERTEXT_LIMIT, PLAINTEXT_LIMIT)
    };
    if input.is_empty() || input.len() > input_limit {
        bail!("Invalid remembered browser session");
    }
    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let success = unsafe {
        if protect {
            CryptProtectData(
                &source,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &source,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if success == 0 || output.pbData.is_null() {
        if !output.pbData.is_null() {
            unsafe { LocalFree(output.pbData.cast()) };
        }
        bail!("Windows could not protect the remembered browser session");
    }
    if output.cbData == 0 || output.cbData as usize > output_limit {
        unsafe {
            std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
            LocalFree(output.pbData.cast());
        }
        bail!("Invalid remembered browser session");
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let result = bytes.to_vec();
    unsafe {
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        LocalFree(output.pbData.cast());
    }
    Ok(result)
}

pub(crate) fn load(path: &Path, cancel: Option<&AtomicBool>) -> Option<Vec<u8>> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return None;
    }
    let directory = path.parent()?;
    if let Err(error) = protect_directory(directory, cancel) {
        if !matches!(error, crate::platform::private::ProtectError::Cancelled) {
            logging::warn(format!(
                "cookies cache load failed stage=protect reason={}",
                error.detail()
            ));
        }
        return None;
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            logging::warn(format!(
                "cookies cache load failed stage=open {}",
                logging::io_error(&error)
            ));
            return None;
        }
    };
    let metadata = match file.metadata() {
        Ok(metadata) => metadata,
        Err(error) => {
            logging::warn(format!(
                "cookies cache load failed stage=metadata {}",
                logging::io_error(&error)
            ));
            return None;
        }
    };
    if !metadata.is_file() || metadata.len() > CIPHERTEXT_LIMIT as u64 {
        logging::warn(format!(
            "cookies cache load rejected reason=invalid_metadata size={} limit={CIPHERTEXT_LIMIT}",
            metadata.len()
        ));
        let _ = fs::remove_file(path);
        return None;
    }
    let mut ciphertext = Vec::with_capacity(metadata.len() as usize);
    if let Err(error) = file
        .take(CIPHERTEXT_LIMIT as u64 + 1)
        .read_to_end(&mut ciphertext)
    {
        logging::warn(format!(
            "cookies cache load failed stage=read {}",
            logging::io_error(&error)
        ));
        return None;
    }
    if ciphertext.len() > CIPHERTEXT_LIMIT {
        logging::warn(format!(
            "cookies cache load rejected reason=size_limit size={} limit={CIPHERTEXT_LIMIT}",
            ciphertext.len()
        ));
        return None;
    }
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return None;
    }
    let mut plaintext = match dpapi(&ciphertext, false) {
        Ok(plaintext) => plaintext,
        Err(error) => {
            logging::warn(format!(
                "cookies cache load failed stage=decrypt reason={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            let _ = fs::remove_file(path);
            return None;
        }
    };
    let size = plaintext.len();
    let cookies = validate_plaintext(&plaintext, now()).map(<[u8]>::to_vec);
    plaintext.fill(0);
    if cookies.is_none() {
        logging::debug(format!(
            "cookies cache rejected reason=invalid_or_expired size={size}"
        ));
        let _ = fs::remove_file(path);
    }
    cookies
}

pub(crate) fn has_valid(path: &Path, cancel: Option<&AtomicBool>) -> bool {
    load(path, cancel).is_some()
}

#[cfg(test)]
pub(crate) fn forget(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn store(path: &Path, cookies: &[u8], cancel: Option<&AtomicBool>) -> Result<()> {
    let now = now();
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
    if cancelled() {
        bail!("Cannot save an invalid or cancelled browser session");
    }
    if !validate_cookies(cookies, now) {
        logging::warn("cookies cache rejected invalid snapshot");
        bail!("Cannot save an invalid or cancelled browser session");
    }
    let mut plaintext = Vec::with_capacity(16 + cookies.len());
    plaintext.extend_from_slice(MAGIC);
    plaintext.extend_from_slice(&now.to_be_bytes());
    plaintext.extend_from_slice(cookies);
    let encrypted = dpapi(&plaintext, true);
    plaintext.fill(0);
    let ciphertext = encrypted?;
    if cancelled() {
        bail!("Playback cancelled");
    }
    let directory = path.parent().ok_or_else(|| {
        logging::error("cookies cache save failed stage=directory");
        anyhow!("Cannot locate the remembered browser session directory")
    })?;
    if let Err(error) = fs::create_dir_all(directory) {
        logging::error(format!(
            "cookies cache save failed stage=create_dir {}",
            logging::io_error(&error)
        ));
        return Err(error.into());
    }
    if let Err(error) = protect_directory(directory, cancel) {
        if !matches!(error, crate::platform::private::ProtectError::Cancelled) {
            logging::error(format!(
                "cookies cache save failed stage=protect reason={}",
                error.detail()
            ));
        }
        bail!("Cannot save the protected browser session");
    }
    let temporary = directory.join(format!("session-{}.tmp", random_token()));
    let result = (|| -> std::result::Result<(), (&'static str, std::io::Error)> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| ("create_temp", error))?;
        file.write_all(&ciphertext)
            .map_err(|error| ("write", error))?;
        file.sync_all().map_err(|error| ("sync", error))?;
        drop(file);
        if cancelled() {
            let _ = fs::remove_file(&temporary);
            return Err((
                "cancelled",
                std::io::Error::new(std::io::ErrorKind::Interrupted, "playback cancelled"),
            ));
        }
        fs::rename(&temporary, path).map_err(|error| ("rename", error))
    })();
    if let Err((stage, error)) = result {
        if stage != "cancelled" {
            logging::error(format!(
                "cookies cache save failed stage={stage} {}",
                logging::io_error(&error)
            ));
        }
        let _ = fs::remove_file(temporary);
        bail!("Cannot save the protected browser session");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const COOKIES: &[u8] = b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsynthetic\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsynthetic\n";

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_protects_the_session_for_the_current_user() {
        let now = now();
        let mut plaintext = MAGIC.to_vec();
        plaintext.extend_from_slice(&now.to_be_bytes());
        plaintext.extend_from_slice(COOKIES);
        let encrypted = dpapi(&plaintext, true).unwrap();
        assert_ne!(encrypted, plaintext);
        let decrypted = dpapi(&encrypted, false).unwrap();
        assert_eq!(validate_plaintext(&decrypted, now), Some(COOKIES));
    }

    #[test]
    fn remembered_session_requires_recent_valid_youtube_cookies() {
        let now = 1_800_000_000_u64;
        let mut plaintext = MAGIC.to_vec();
        plaintext.extend_from_slice(&now.to_be_bytes());
        plaintext.extend_from_slice(COOKIES);
        assert_eq!(validate_plaintext(&plaintext, now), Some(COOKIES));
        assert!(validate_plaintext(&plaintext, now + MAX_AGE).is_some());
        assert!(validate_plaintext(&plaintext, now + MAX_AGE + 1).is_none());
        assert!(validate_plaintext(&plaintext, now - CLOCK_SKEW - 1).is_none());
        assert!(!validate_cookies(
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tvalue\n",
            now
        ));
        for invalid in [
            b"# Netscape HTTP Cookie File\n.evil.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsecret\n"
                .as_slice(),
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1\tSAPISID\texpired\n",
            b"# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tbad\rvalue\n",
        ] {
            assert!(!validate_cookies(invalid, now));
        }
    }
}
