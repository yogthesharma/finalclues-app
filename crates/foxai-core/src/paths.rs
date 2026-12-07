//! Cross-platform locations used by FinalClues.
//!
//! The configuration lives in `~/.config/finalclues/config.toml` on macOS (not
//! `~/Library/Application Support`, so that the path documented to users stays
//! the same on every Unix), `%APPDATA%\finalclues\config.toml` on Windows and
//! `$XDG_CONFIG_HOME/finalclues/config.toml` elsewhere.
//!
//! Two environment variables exist mainly for tests and development:
//!
//! - `FOXAI_CONFIG_DIR` replaces the directory that holds `config.toml`.
//! - `FOXAI_DATA_DIR` replaces the directory that holds logs and the pidfile.

use std::env;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Errors from resolving platform directories.
#[derive(Debug, Error)]
pub enum PathError {
    /// The home directory could not be determined.
    #[error("could not determine the home directory")]
    Home,
    /// The platform configuration directory could not be determined.
    #[error("could not determine the platform configuration directory")]
    Config,
    /// The platform data directory could not be determined.
    #[error("could not determine the platform data directory")]
    Data,
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Directory holding the FinalClues configuration.
pub fn config_dir() -> Result<PathBuf, PathError> {
    if let Some(dir) = env_path("FOXAI_CONFIG_DIR") {
        return Ok(dir);
    }

    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().ok_or(PathError::Home)?;
        Ok(home.join(".config").join("finalclues"))
    }

    #[cfg(not(target_os = "macos"))]
    {
        Ok(dirs::config_dir()
            .ok_or(PathError::Config)?
            .join("finalclues"))
    }
}

/// Path of `config.toml`.
pub fn config_file() -> Result<PathBuf, PathError> {
    Ok(config_dir()?.join("config.toml"))
}

/// Directory for logs and the app pidfile.
pub fn data_dir() -> Result<PathBuf, PathError> {
    if let Some(dir) = env_path("FOXAI_DATA_DIR") {
        return Ok(dir);
    }
    Ok(dirs::data_local_dir()
        .ok_or(PathError::Data)?
        .join("finalclues"))
}

/// Directory holding application logs.
pub fn log_dir() -> Result<PathBuf, PathError> {
    Ok(data_dir()?.join("logs"))
}

/// Log file of the GUI process.
pub fn app_log_file() -> Result<PathBuf, PathError> {
    Ok(log_dir()?.join("app.log"))
}

/// Pidfile of the GUI process.
pub fn pid_file() -> Result<PathBuf, PathError> {
    Ok(data_dir()?.join("finalclues.pid"))
}

/// Create the parent directory of `path`, if there is one.
pub fn ensure_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}
