use super::{Result, StorageError};
use crate::data::auth::Credentials;
use crate::platform::logging;

const CREDENTIAL_SERVICE: &str = "feedless-yt";
const CREDENTIAL_USER: &str = "google-session";

fn credential_entry() -> Result<keyring::Entry> {
    keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER).map_err(|error| {
        logging::error(format!(
            "credentials failed stage=entry error={}",
            logging::sanitize_untrusted(&error.to_string(), 160)
        ));
        error.into()
    })
}

pub(crate) fn load_credentials() -> Result<Option<Credentials>> {
    let entry = credential_entry()?;
    match entry.get_password() {
        Ok(value) => serde_json::from_str(&value).map(Some).map_err(|error| {
            logging::error(format!(
                "credentials failed stage=load_parse {}",
                logging::json_error(&error)
            ));
            error.into()
        }),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => {
            logging::error(format!(
                "credentials failed stage=load error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            Err(StorageError::Keyring(error))
        }
    }
}

pub(crate) fn save_credentials(credentials: &Credentials) -> Result<()> {
    let entry = credential_entry()?;
    let serialized = serde_json::to_string(credentials).map_err(|error| {
        logging::error(format!(
            "credentials failed stage=save_serialize {}",
            logging::json_error(&error)
        ));
        StorageError::from(error)
    })?;
    entry.set_password(&serialized).map_err(|error| {
        logging::error(format!(
            "credentials failed stage=save error={}",
            logging::sanitize_untrusted(&error.to_string(), 160)
        ));
        StorageError::Keyring(error)
    })
}

pub(crate) fn delete_credentials() -> Result<()> {
    let entry = credential_entry()?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => {
            logging::error(format!(
                "credentials failed stage=delete error={}",
                logging::sanitize_untrusted(&error.to_string(), 160)
            ));
            Err(StorageError::Keyring(error))
        }
    }
}
