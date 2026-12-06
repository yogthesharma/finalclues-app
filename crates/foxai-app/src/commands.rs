//! Tauri commands used by the settings window.
//!
//! Configuration reads and writes go through [`foxai_core::config`] so the
//! settings page edits exactly the same file as `foxai config`. Account status
//! and the privacy notice use the `foxai_core` auth/API clients.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::config::{Config, ConfigFile, ValueKind, key_spec, valid_keys};
use foxai_core::paths;
use foxai_core::token_store::{KeyringTokenStore, MemoryTokenStore, TokenStore};
use serde::Serialize;
use serde_json::Value;

/// One editable configuration key with its current value and schema.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    /// Dotted key path.
    pub key: String,
    /// Current value as display text.
    pub value: String,
    /// Value type (`bool`, `int`, `float`, `string`, `stringlist`).
    pub kind: String,
    /// One-line description.
    pub description: String,
}

/// Account status shown by the settings window.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    /// True when a refresh token is stored.
    pub logged_in: bool,
    /// Signed-in email.
    pub email: String,
    /// `credits` or `none` (C1/C7).
    pub plan: String,
    /// Prepaid USD balance in integer cents; may be negative (C7).
    pub balance_cents: i64,
    /// Voice minutes left; `-1` means unlimited.
    pub minutes: i64,
    /// True when the plan has unlimited minutes.
    pub unlimited: bool,
    /// Website account page for adding credits; empty when `account.site_url`
    /// is not configured.
    pub buy_url: String,
}

/// The privacy and usage notice (C5).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    /// Current notice version.
    pub version: i64,
    /// Human-readable notice URL.
    pub url: String,
    /// Notice markdown, when it could be downloaded.
    pub markdown: String,
}

/// Contents of the diagram file, for the diagram window.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagramView {
    /// True when a diagram was loaded.
    pub ok: bool,
    /// Path of the diagram file.
    pub path: String,
    /// Markdown source.
    pub content: String,
    /// Human-readable error, when loading failed.
    pub error: String,
}

fn kind_name(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Bool => "bool",
        ValueKind::Int => "int",
        ValueKind::Float => "float",
        ValueKind::String => "string",
        ValueKind::StringList => "stringlist",
    }
}

fn config_path() -> Result<PathBuf, String> {
    paths::config_file().map_err(|error| error.to_string())
}

fn load_config_file() -> Result<ConfigFile, String> {
    let path = config_path()?;
    ConfigFile::load(&path).map_err(|error| error.to_string())
}

fn load_config() -> Result<(ConfigFile, Config), String> {
    let file = load_config_file()?;
    let config = file.config().map_err(|error| error.to_string())?;
    Ok((file, config))
}

fn build_auth(config: &Config) -> AuthManager {
    let api = ApiClient::new(config.account.api_base_url.clone());
    let store: Arc<dyn TokenStore> =
        if std::env::var("FOXAI_DISABLE_KEYCHAIN").as_deref() == Ok("1") {
            Arc::new(MemoryTokenStore::new())
        } else {
            Arc::new(KeyringTokenStore::default())
        };
    AuthManager::new(api, store)
}

/// Every configurable key, with its current value, for `foxai config list`.
#[tauri::command]
pub fn config_list() -> Result<Vec<ConfigEntry>, String> {
    let file = load_config_file()?;
    let mut entries = Vec::new();
    for key in valid_keys() {
        let Some(spec) = key_spec(&key) else {
            continue;
        };
        let value = file.get(&key).map_err(|error| error.to_string())?;
        entries.push(ConfigEntry {
            key,
            value,
            kind: kind_name(spec.kind).to_owned(),
            description: spec.description.to_owned(),
        });
    }
    Ok(entries)
}

/// Set one config key, validating it against the schema. Returns the new value.
#[tauri::command]
pub fn config_set(key: String, value: String) -> Result<String, String> {
    let path = config_path()?;
    let mut file = ConfigFile::load(&path).map_err(|error| error.to_string())?;
    file.set(&key, &value).map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    file.get(&key).map_err(|error| error.to_string())
}

/// Logged-in account status, or a logged-out status when there is no session.
#[tauri::command]
pub async fn account_status() -> Result<AccountStatus, String> {
    let (_, config) = load_config()?;
    let auth = build_auth(&config);
    let buy_url = foxai_core::config::account_url(&config.account.site_url).unwrap_or_default();
    if !auth.is_logged_in() {
        return Ok(AccountStatus {
            logged_in: false,
            email: config.account.email.clone(),
            plan: String::new(),
            balance_cents: 0,
            minutes: 0,
            unlimited: false,
            buy_url,
        });
    }
    let me = auth.me().await.map_err(|error| error.to_string())?;
    Ok(AccountStatus {
        logged_in: true,
        email: me.email,
        plan: me.plan,
        balance_cents: me.balance_cents,
        minutes: me.mins_left,
        unlimited: me.mins_left < 0,
        buy_url,
    })
}

/// Open the website account page in the browser so the user can add credits.
#[tauri::command]
pub fn open_buy_page() -> Result<(), String> {
    let (_, config) = load_config()?;
    let url = foxai_core::config::account_url(&config.account.site_url)
        .ok_or_else(|| "Set `account.site_url` to your Fox AI website URL first".to_owned())?;
    open::that(&url).map_err(|error| error.to_string())
}

/// Fetch the current privacy and usage notice and its markdown (C5).
#[tauri::command]
pub async fn notice() -> Result<NoticeView, String> {
    let (_, config) = load_config()?;
    let api = ApiClient::new(config.account.api_base_url.clone());
    let notice = api.notice().await.map_err(|error| error.to_string())?;
    let markdown = api
        .download_markdown(&notice.markdown_url)
        .await
        .unwrap_or_default();
    Ok(NoticeView {
        version: notice.version,
        url: notice.url,
        markdown,
    })
}

/// Record acceptance of the notice and store the accepted version (C5).
#[tauri::command]
pub async fn notice_accept(version: i64) -> Result<i64, String> {
    let (mut file, config) = load_config()?;
    let auth = build_auth(&config);
    let response = auth
        .accept_notice(version)
        .await
        .map_err(|error| error.to_string())?;
    file.set_int("notice.accepted_version", response.version)
        .map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    Ok(response.version)
}

/// Resolve the diagram markdown path.
///
/// Mirrors the legacy `get-diagram` handler: `DIAGRAM_FILE` (relative paths are
/// resolved against `cwd`) or `<data>/diagram.md`.
pub fn diagram_path(configured: Option<&str>, data_dir: &Path, cwd: &Path) -> PathBuf {
    match configured.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            }
        }
        None => data_dir.join("diagram.md"),
    }
}

/// The diagram markdown the diagram window renders. The file is read fresh on
/// every request so edits show up the next time the overlay is toggled.
#[tauri::command]
pub fn get_diagram() -> DiagramView {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let data_dir = paths::data_dir().unwrap_or_else(|_| cwd.clone());
    let configured = std::env::var("DIAGRAM_FILE").ok();
    let path = diagram_path(configured.as_deref(), &data_dir, &cwd);
    let display = path.display().to_string();

    if !path.exists() {
        let content = format!(
            "# Diagram not found\n\nCreate this file and add a Mermaid fenced code block:\n\n`{display}`\n\nSet `DIAGRAM_FILE` to use a different path."
        );
        return DiagramView {
            ok: false,
            path: display,
            content,
            error: "Diagram file not found".to_owned(),
        };
    }

    match std::fs::read_to_string(&path) {
        Ok(content) => DiagramView {
            ok: true,
            path: display,
            content,
            error: String::new(),
        },
        Err(error) => DiagramView {
            ok: false,
            path: display.clone(),
            content: format!("# Could not read diagram\n\n`{display}`\n\n{error}"),
            error: error.to_string(),
        },
    }
}

/// Hide the calling window (the overlay close button).
#[tauri::command]
pub fn close_window(window: tauri::WebviewWindow) {
    let _ = window.hide();
}

/// The overlay panels have a fixed size now, so this is a no-op kept for the
/// renderer's fit-to-content call.
#[tauri::command]
pub fn resize_llm_window_for_content(_content_metrics: Option<Value>) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagram_path_defaults_to_data_dir() {
        let path = diagram_path(None, Path::new("/data/foxai"), Path::new("/work"));
        assert_eq!(path, PathBuf::from("/data/foxai/diagram.md"));
    }

    #[test]
    fn diagram_path_honours_env_and_resolves_relative() {
        let path = diagram_path(
            Some("  ./diagrams/x.md  "),
            Path::new("/data"),
            Path::new("/work"),
        );
        assert_eq!(path, PathBuf::from("/work/./diagrams/x.md"));

        let path = diagram_path(Some("/abs/d.md"), Path::new("/data"), Path::new("/work"));
        assert_eq!(path, PathBuf::from("/abs/d.md"));
    }

    #[test]
    fn blank_env_override_falls_back_to_default() {
        let path = diagram_path(Some("   "), Path::new("/data"), Path::new("/work"));
        assert_eq!(path, PathBuf::from("/data/diagram.md"));
    }
}
