//! Storage for the long-lived refresh token.
//!
//! The refresh token is never written to `config.toml` or to logs. The real
//! implementation uses the OS keychain (C1); the in-memory implementation is
//! for tests and for environments where a keychain is unavailable.

use std::sync::Mutex;

use thiserror::Error;

/// Keychain service name required by C1.
pub const KEYRING_SERVICE: &str = "finalclues";
/// Keychain account name required by C1.
pub const KEYRING_ACCOUNT: &str = "refresh_token";

/// Errors from a token store.
#[derive(Debug, Error)]
pub enum TokenStoreError {
    /// The OS keychain failed.
    #[error("OS keychain error: {0}")]
    Keyring(#[from] keyring::Error),
}

/// Persists the refresh token across invocations.
pub trait TokenStore: Send + Sync {
    /// Return the stored refresh token, or `None` when the user is logged out.
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError>;
    /// Store (or replace) the refresh token.
    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError>;
    /// Delete the stored refresh token. Deleting a missing entry succeeds.
    fn delete_refresh_token(&self) -> Result<(), TokenStoreError>;
}

/// Refresh token storage backed by the OS keychain.
#[derive(Debug, Clone)]
pub struct KeyringTokenStore {
    service: String,
    account: String,
}

impl KeyringTokenStore {
    /// Create a store for the given keychain service and account.
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, TokenStoreError> {
        Ok(keyring::Entry::new(&self.service, &self.account)?)
    }
}

impl Default for KeyringTokenStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
}

impl TokenStore for KeyringTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        match self.entry()?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        self.entry()?.set_password(token)?;
        Ok(())
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

/// In-memory token store used by tests and by `FOXAI_DISABLE_KEYCHAIN=1`.
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    token: Mutex<Option<String>>,
}

impl MemoryTokenStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a store that already holds `token`.
    pub fn with_token(token: impl Into<String>) -> Self {
        Self {
            token: Mutex::new(Some(token.into())),
        }
    }

    /// Return a copy of the current token without going through the trait.
    pub fn token(&self) -> Option<String> {
        self.token
            .lock()
            .expect("memory token store mutex is not poisoned")
            .clone()
    }
}

impl TokenStore for MemoryTokenStore {
    fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
        Ok(self.token())
    }

    fn set_refresh_token(&self, token: &str) -> Result<(), TokenStoreError> {
        *self
            .token
            .lock()
            .expect("memory token store mutex is not poisoned") = Some(token.to_owned());
        Ok(())
    }

    fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
        *self
            .token
            .lock()
            .expect("memory token store mutex is not poisoned") = None;
        Ok(())
    }
}
