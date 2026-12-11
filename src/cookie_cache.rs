use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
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
    cookie_bridge,
    private::{protect_directory, random_token},
};

const FILE_NAME: &str = "youtube-cookies.dpapi";
const MAGIC: &[u8; 8] = b"FYTCOOK1";
const MAX_AGE: u64 = 7 * 24 * 60 * 60;
const CLOCK_SKEW: u64 = 5 * 60;
const COOKIE_LIMIT: usize = 512 * 1024;
const PLAINTEXT_LIMIT: usize = COOKIE_LIMIT + 16;
const CIPHERTEXT_LIMIT: usize = PLAINTEXT_LIMIT + 64 * 1024;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn path() -> Result<PathBuf> {
    Ok(cookie_bridge::connector_directory()?.join(FILE_NAME))
}

fn validate_cookies(bytes: &[u8], now: u64) -> bool {
    if bytes.is_empty() || bytes.len() > COOKIE_LIMIT {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    if !text.lines().take(5).any(|line| {
        matches!(
            line.trim_end_matches('\r'),
            "# Netscape HTTP Cookie File" | "# HTTP Cookie File"
        )
    }) {
        return false;
    }
    let mut signed_in = false;
    let mut cookie_count = 0;
    for line in text.lines() {
        if line.len() > 16 * 1024 {
            return false;
        }
        let (line, _http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(line) => (line, true),
            None if line.starts_with('#') || line.is_empty() => continue,
            None => (line, false),
        };
        cookie_count += 1;
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 7 {
            return false;
        }
        let (domain, subdomains) = match fields[0].strip_prefix('.') {
            Some(domain) => (domain, true),
            None => (fields[0], false),
        };
        let domain = domain.to_ascii_lowercase();
        if cookie_count > 1024
            || !(domain == "youtube.com" || domain.ends_with(".youtube.com"))
            || domain.len() > 253
            || domain.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            || !matches!(fields[1], "TRUE" | "FALSE")
            || (fields[1] == "TRUE") != subdomains
            || !fields[2].starts_with('/')
            || fields[2].len() > 2048
            || fields[2]
                .bytes()
                .any(|byte| !(0x21..=0x7e).contains(&byte) || byte == b';')
            || !matches!(fields[3], "TRUE" | "FALSE")
            || fields[5].is_empty()
            || fields[5].len() > 256
            || !fields[5]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
            || fields[6].len() > 8192
            || fields[6].chars().any(char::is_control)
        {
            return false;
        }
        let Ok(expires) = fields[4].parse::<u64>() else {
            return false;
        };
        signed_in |= matches!(
            fields[5],
            "SAPISID" | "__Secure-3PAPISID" | "__Secure-1PAPISID"
        ) && !fields[6].is_empty()
            && (expires == 0 || expires > now)
            && fields[2] == "/"
            && ((!subdomains && domain == "www.youtube.com")
                || (subdomains && domain == "youtube.com"));
    }
    signed_in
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
    let input_limit = if protect {
        PLAINTEXT_LIMIT
    } else {
        CIPHERTEXT_LIMIT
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
    let limit = if protect {
        CIPHERTEXT_LIMIT
    } else {
        PLAINTEXT_LIMIT
    };
    if output.cbData == 0 || output.cbData as usize > limit {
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

pub(crate) fn load(cancel: &AtomicBool) -> Option<Vec<u8>> {
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let path = path().ok()?;
    let directory = path.parent()?;
    if protect_directory(directory, cancel).is_err() {
        return None;
    }
    let file = File::open(&path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > CIPHERTEXT_LIMIT as u64 {
        let _ = fs::remove_file(path);
        return None;
    }
    let mut ciphertext = Vec::with_capacity(metadata.len() as usize);
    if file
        .take(CIPHERTEXT_LIMIT as u64 + 1)
        .read_to_end(&mut ciphertext)
        .is_err()
        || ciphertext.len() > CIPHERTEXT_LIMIT
        || cancel.load(Ordering::Acquire)
    {
        return None;
    }
    let Ok(mut plaintext) = dpapi(&ciphertext, false) else {
        let _ = fs::remove_file(path);
        return None;
    };
    let cookies = validate_plaintext(&plaintext, now()).map(<[u8]>::to_vec);
    plaintext.fill(0);
    if cookies.is_none() {
        let _ = fs::remove_file(path);
    }
    cookies
}

/// Whether a remembered session exists and still validates (unexpired,
/// signed-in). Loads and validates rather than merely checking the file,
/// so a stale or corrupt cache never reads as connected.
pub(crate) fn has_valid(cancel: &AtomicBool) -> bool {
    load(cancel).is_some()
}

#[cfg(test)]
pub(crate) fn forget() -> Result<()> {
    match path().and_then(|path| match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }) {
        Ok(()) => Ok(()),
        Err(_) => bail!("Cannot forget the protected browser session"),
    }
}

pub(crate) fn store(cookies: &[u8], cancel: &AtomicBool) -> Result<()> {
    let now = now();
    if cancel.load(Ordering::Acquire) || !validate_cookies(cookies, now) {
        bail!("Cannot save an invalid or cancelled browser session");
    }
    let mut plaintext = Vec::with_capacity(16 + cookies.len());
    plaintext.extend_from_slice(MAGIC);
    plaintext.extend_from_slice(&now.to_be_bytes());
    plaintext.extend_from_slice(cookies);
    let encrypted = dpapi(&plaintext, true);
    plaintext.fill(0);
    let ciphertext = encrypted?;
    if cancel.load(Ordering::Acquire) {
        bail!("Playback cancelled");
    }
    let target = path()?;
    let directory = target
        .parent()
        .ok_or_else(|| anyhow!("Cannot locate the remembered browser session directory"))?;
    fs::create_dir_all(directory)?;
    protect_directory(directory, cancel)?;
    let temporary = directory.join(format!("session-{}.tmp", random_token()));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&ciphertext)?;
        file.sync_all()?;
        drop(file);
        if cancel.load(Ordering::Acquire) {
            let _ = fs::remove_file(&temporary);
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "playback cancelled",
            ));
        }
        fs::rename(&temporary, &target)
    })();
    if result.is_err() {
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
