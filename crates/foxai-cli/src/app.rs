//! Shared command context.

use std::env;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;
use foxai_core::token_store::{KeyringTokenStore, MemoryTokenStore, TokenStore};

/// Everything a command needs. Config is loaded once and written explicitly so
/// comment-preserving edits are easy to follow.
pub struct App {
    /// The loaded configuration file.
    pub config_file: ConfigFile,
    /// Authentication state for this invocation.
    pub auth: AuthManager,
}

impl App {
    /// Load the configuration and construct the API/auth client.
    pub fn load() -> Result<Self> {
        let path = paths::config_file().context("could not resolve the config path")?;
        let config_file = ConfigFile::load(&path)?;
        let config = config_file.config()?;
        let api = ApiClient::new(config.account.api_base_url.clone());
        let store: Arc<dyn TokenStore> = if env::var("FOXAI_DISABLE_KEYCHAIN").as_deref() == Ok("1")
        {
            Arc::new(MemoryTokenStore::new())
        } else {
            Arc::new(KeyringTokenStore::default())
        };
        Ok(Self {
            auth: AuthManager::new(api, store),
            config_file,
        })
    }

    /// The typed configuration.
    pub fn config(&self) -> Result<Config> {
        Ok(self.config_file.config()?)
    }

    /// Path of `config.toml`.
    pub fn config_path(&self) -> &Path {
        self.config_file.path()
    }
}
