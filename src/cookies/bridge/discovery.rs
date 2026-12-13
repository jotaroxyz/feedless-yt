use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use anyhow::{anyhow, bail, Result};

use crate::platform::private::{protect_directory, random_token};

use super::{
    framing::read_file,
    protocol::{Descriptor, Failure, DESCRIPTOR_LIMIT},
};

#[cfg(windows)]
pub(crate) fn connector_directory() -> Result<PathBuf> {
    crate::platform::storage::state_path()
        .and_then(|path| path.parent().map(|parent| parent.join("browser-connector")))
        .ok_or_else(|| anyhow!("Cannot locate the browser connector app data directory"))
}

pub(super) struct Discovery {
    pub(super) path: PathBuf,
    pub(super) bytes: Vec<u8>,
}

impl Discovery {
    pub(super) fn publish(
        directory: &Path,
        descriptor: &Descriptor,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        fs::create_dir_all(directory)
            .map_err(|_| anyhow!("Cannot create the browser connector directory"))?;
        protect_directory(directory, cancel)?;
        let path = directory.join("connection.json");
        let temporary = directory.join(format!("connection-{}.tmp", random_token()));
        let bytes = serde_json::to_vec(descriptor)
            .map_err(|_| anyhow!(Failure::InvalidResponse.message()))?;
        let result = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            drop(file);
            fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
            bail!("Cannot publish the private browser connector connection");
        }
        Ok(Self { path, bytes })
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if read_file(&self.path, DESCRIPTOR_LIMIT).is_ok_and(|bytes| bytes == self.bytes) {
            let _ = fs::remove_file(&self.path);
        }
    }
}
