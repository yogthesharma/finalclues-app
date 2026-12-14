//! Shared FinalClues client library.
//!
//! This crate contains everything the `finalclues` CLI needs and the future Tauri
//! application will reuse: the configuration file, platform paths, the token
//! store (a user-only `credentials` file by default), and the typed fox-api
//! client for the C1, C2 and C5 contracts.
//!
//! No UI or GUI dependencies belong here.

pub mod api;
pub mod auth;
pub mod balance;
pub mod config;
pub mod device_flow;
pub mod paths;
pub mod platform;
pub mod telemetry;
pub mod token_store;
pub mod update;

pub use api::ApiClient;
pub use auth::{AuthError, AuthManager, PollTiming};
pub use config::{Config, ConfigError, ConfigFile};
pub use device_flow::{CancelToken, DeviceFlowProgress};
pub use token_store::{
    CachedTokenStore, FileTokenStore, KeyringTokenStore, MemoryTokenStore, MigratingTokenStore,
    TokenStore, default_token_store,
};
pub use update::{HttpClient, InstallPaths, LatestManifest, ReqwestHttp, UpdateError};

/// The FinalClues client version from the crate metadata.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
