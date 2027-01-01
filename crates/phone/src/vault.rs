//! Where the phone keeps what lets it in: each server's token, encrypted with
//! a key that Android's Keystore never hands out.

use butler_protocol::ServerId;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[cfg(target_os = "android")]
    #[error("Android could not keep this phone's access safe: {0}")]
    Keystore(#[from] keyring_core::Error),
    #[cfg(not(target_os = "android"))]
    #[error("Could not keep the access: {0}")]
    File(#[from] std::io::Error),
}

#[cfg(target_os = "android")]
mod place {
    use super::{ServerId, VaultError};
    use crate::alerts;
    use android_native_keyring_store::{Store, by_store::store::StoreConfig};
    use keyring_core::{Entry, Error};

    const SERVICE: &str = "butler-server";

    /// Call before the others.
    pub fn open() -> Result<(), VaultError> {
        if keyring_core::get_default_store().is_none() {
            // There may be no window yet, which is where the store would look.
            let context = alerts::system::context().ok_or(Error::NoDefaultStore)?;
            let store = Store::new_with_context(context, StoreConfig::default())?;
            keyring_core::set_default_store(store);
        }
        Ok(())
    }

    fn entry(server: ServerId) -> Result<Entry, VaultError> {
        Ok(Entry::new(SERVICE, &server.to_string())?)
    }

    pub fn keep(server: ServerId, token: &str) -> Result<(), VaultError> {
        Ok(entry(server)?.set_password(token)?)
    }

    pub fn token(server: ServerId) -> Result<Option<String>, VaultError> {
        match entry(server)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(Error::NoEntry) => Ok(None),
            Err(problem) => Err(problem.into()),
        }
    }

    pub fn forget(server: ServerId) -> Result<(), VaultError> {
        match entry(server)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(problem) => Err(problem.into()),
        }
    }
}

/// The window for working on the app has files that only its user can read.
#[cfg(not(target_os = "android"))]
mod place {
    use super::{ServerId, VaultError};
    use crate::saved;
    use std::{fs, io, path::PathBuf};

    pub fn open() -> Result<(), VaultError> {
        Ok(())
    }

    fn file(server: ServerId) -> PathBuf {
        saved::folder().join(format!("token-{server}"))
    }

    pub fn keep(server: ServerId, token: &str) -> Result<(), VaultError> {
        Ok(saved::write(&file(server), token.as_bytes())?)
    }

    pub fn token(server: ServerId) -> Result<Option<String>, VaultError> {
        match fs::read_to_string(file(server)) {
            Ok(token) => Ok(Some(token)),
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(problem) => Err(problem.into()),
        }
    }

    pub fn forget(server: ServerId) -> Result<(), VaultError> {
        match fs::remove_file(file(server)) {
            Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem.into()),
            _ => Ok(()),
        }
    }
}

pub use place::{forget, keep, open, token};
