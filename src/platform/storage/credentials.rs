use super::{Result, StorageError};
use crate::data::auth::Credentials;

const CREDENTIAL_SERVICE: &str = "feedless-yt";
const CREDENTIAL_USER: &str = "google-session";

fn credential_entry() -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER)?)
}

pub(crate) fn load_credentials() -> Result<Option<Credentials>> {
    match credential_entry()?.get_password() {
        Ok(value) => Ok(Some(serde_json::from_str(&value)?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(StorageError::Keyring(error)),
    }
}

pub(crate) fn save_credentials(credentials: &Credentials) -> Result<()> {
    credential_entry()?.set_password(&serde_json::to_string(credentials)?)?;
    Ok(())
}

pub(crate) fn delete_credentials() -> Result<()> {
    match credential_entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(StorageError::Keyring(error)),
    }
}
