use super::{Result, StorageError};
use crate::data::{model::LocalState, preferences::Preferences};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) const APP_DATA_VENDOR: &str = "jotaroxyz";
pub(super) const APP_DATA_DIR_NAME: &str = "feedless-yt";

pub(super) fn app_data_dir_from(mut base: PathBuf) -> PathBuf {
    base.push(APP_DATA_VENDOR);
    base.push(APP_DATA_DIR_NAME);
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
    read_json_or_default(path)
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
    read_json_or_default(&path)
}

fn read_json_or_default<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn save_json(path: &Path, state: &impl Serialize) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(StorageError::AppDataMissing);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(state)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}
pub(crate) fn clear_local_data(state_path: &Path) -> std::io::Result<()> {
    if state_path.as_os_str().is_empty() {
        return Ok(());
    }
    let preferences = state_path.with_file_name("preferences.json");
    for path in [
        state_path.to_path_buf(),
        state_path.with_extension("tmp"),
        preferences.clone(),
        preferences.with_extension("tmp"),
    ] {
        remove_if_exists(&path)?;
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
