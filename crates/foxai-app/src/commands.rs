//! Tauri commands used by the settings window.
//!
//! Configuration reads and writes go through [`foxai_core::config`] so the
//! settings page edits exactly the same file as `finalclues config`. Account status
//! and the privacy notice use the `foxai_core` auth/API clients.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use foxai_core::api::{ApiClient, DeviceCodeRequest, DeviceTokenResponse};
use foxai_core::auth::{AuthError, AuthManager, PollTiming};
use foxai_core::balance::balance_summary;
use foxai_core::config::{Config, ConfigFile, ValueKind, key_spec, valid_keys};
use foxai_core::device_flow::{CancelToken, DeviceFlowProgress};
use foxai_core::paths;
use foxai_core::platform;
use foxai_core::token_store::{KeyringTokenStore, MemoryTokenStore, TokenStore};
use serde::Serialize;
use serde_json::Value;
use tauri::{Emitter as _, Manager as _};

use crate::session::Session;
use crate::windows;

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
    /// Balance line formatted by [`foxai_core::balance`] so the app and the CLI
    /// show the same wording (C7); empty while signed out.
    pub balance: String,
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

/// The one in-flight device login started from the settings window.
///
/// Managed by Tauri next to [`Session`]; a new Sign in cancels any previous
/// flow, and the Cancel button cancels the current one.
#[derive(Default)]
pub struct SignInState {
    cancel: Mutex<Option<Arc<CancelToken>>>,
}

impl SignInState {
    /// Begin a new login, cancelling the previous one if it is still running.
    fn begin(&self) -> Arc<CancelToken> {
        let token = Arc::new(CancelToken::new());
        let mut current = self.cancel.lock().expect("sign-in mutex is not poisoned");
        if let Some(previous) = current.replace(Arc::clone(&token)) {
            previous.cancel();
        }
        token
    }

    /// Stop the in-flight login, if any.
    fn cancel(&self) {
        if let Some(token) = self
            .cancel
            .lock()
            .expect("sign-in mutex is not poisoned")
            .take()
        {
            token.cancel();
        }
    }
}

fn emit_settings(app: &tauri::AppHandle, event: &str, payload: Value) {
    if let Err(error) = app.emit_to(
        tauri::EventTarget::webview_window(windows::SETTINGS),
        event,
        payload,
    ) {
        tracing::debug!(error = %error, event, "could not emit a settings event");
    }
}

/// Save the account fields exactly as `finalclues login` does.
fn store_account(response: &DeviceTokenResponse) -> Result<(), String> {
    let path = config_path()?;
    let mut file = ConfigFile::load(&path).map_err(|error| error.to_string())?;
    file.set_string("account.device_id", &response.device_id)
        .map_err(|error| error.to_string())?;
    file.set_string("account.email", &response.user.email)
        .map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())
}

/// Every configurable key, with its current value, for `finalclues config list`.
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

/// A signed-out account status, keeping the cached email only as information
/// (the Account section never shows it while signed out).
fn signed_out_status(config: &Config) -> AccountStatus {
    AccountStatus {
        logged_in: false,
        email: config.account.email.clone(),
        plan: String::new(),
        balance_cents: 0,
        minutes: 0,
        unlimited: false,
        balance: String::new(),
        buy_url: foxai_core::config::account_url(&config.account.site_url).unwrap_or_default(),
    }
}

/// Logged-in account status, or a signed-out status when there is no session.
#[tauri::command]
pub async fn account_status() -> Result<AccountStatus, String> {
    let (_, config) = load_config()?;
    let auth = build_auth(&config);
    if !auth.is_logged_in() {
        return Ok(signed_out_status(&config));
    }
    let me = match auth.me().await {
        Ok(me) => me,
        // A stale refresh token was deleted by the auth manager (C1): show the
        // signed-out state instead of an error.
        Err(AuthError::NotLoggedIn | AuthError::SessionExpired) => {
            return Ok(signed_out_status(&config));
        }
        Err(error) => return Err(error.to_string()),
    };
    Ok(AccountStatus {
        logged_in: true,
        email: me.email,
        plan: me.plan,
        balance_cents: me.balance_cents,
        minutes: me.mins_left,
        unlimited: me.mins_left < 0,
        balance: balance_summary(me.balance_cents, me.mins_left),
        buy_url: foxai_core::config::account_url(&config.account.site_url).unwrap_or_default(),
    })
}

/// Open the website account page in the browser so the user can add credits.
#[tauri::command]
pub fn open_buy_page() -> Result<(), String> {
    let (_, config) = load_config()?;
    let url = foxai_core::config::account_url(&config.account.site_url)
        .ok_or_else(|| "Set `account.site_url` to your FinalClues website URL first".to_owned())?;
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

/// Start the C2 device login from the settings window: open the browser at
/// `verification_uri_complete`, show the user code, then poll in a background
/// task and emit progress/result events to the window.
#[tauri::command]
pub async fn account_sign_in(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SignInState>>,
) -> Result<(), String> {
    let (_, config) = load_config()?;
    let auth = Arc::new(build_auth(&config));
    let request = DeviceCodeRequest {
        client: platform::client_string(),
        device_name: platform::device_name(),
        platform: platform::platform().to_owned(),
    };
    // Register the cancel token first so Cancel pressed while the code request
    // is in flight still stops the flow.
    let cancel = state.begin();
    let code = auth
        .start_device_login(&request)
        .await
        .map_err(|error| error.to_string())?;

    if cancel.is_cancelled() {
        emit_settings(
            &app,
            "signin-result",
            serde_json::json!({
                "ok": false,
                "cancelled": true,
                "error": AuthError::Cancelled.to_string(),
            }),
        );
        return Ok(());
    }

    emit_settings(
        &app,
        "signin-code",
        serde_json::json!({
            "userCode": code.user_code,
            "verificationUri": code.verification_uri,
            "verificationUriComplete": code.verification_uri_complete,
        }),
    );

    if let Err(error) = open::that_detached(&code.verification_uri_complete) {
        tracing::warn!(error = %error, "could not open the sign-in page in the browser");
    }

    let result_app = app.clone();
    let progress_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = auth
            .wait_for_device_login_cancellable(
                &code,
                PollTiming::default(),
                &cancel,
                move |progress| {
                    let state = match progress {
                        DeviceFlowProgress::Pending => "waiting",
                        DeviceFlowProgress::SlowDown => "slow_down",
                    };
                    emit_settings(
                        &progress_app,
                        "signin-status",
                        serde_json::json!({ "state": state }),
                    );
                },
            )
            .await;

        match result {
            Ok(response) => {
                if let Err(error) = store_account(&response) {
                    tracing::warn!(error = %error, "could not store the signed-in account");
                }
                // Keep the live session's in-memory configuration in step so it
                // connects without waiting for a restart.
                if let Some(session) = result_app.try_state::<Arc<Session>>()
                    && let Ok((_, config)) = load_config()
                {
                    session.on_config_changed(config);
                }
                emit_settings(
                    &result_app,
                    "signin-result",
                    serde_json::json!({ "ok": true, "email": response.user.email }),
                );
            }
            Err(AuthError::Cancelled) => emit_settings(
                &result_app,
                "signin-result",
                serde_json::json!({
                    "ok": false,
                    "cancelled": true,
                    "error": AuthError::Cancelled.to_string(),
                }),
            ),
            Err(error) => emit_settings(
                &result_app,
                "signin-result",
                serde_json::json!({ "ok": false, "error": error.to_string() }),
            ),
        }
    });

    Ok(())
}

/// Stop the device login that is polling in the background (the Cancel
/// button). The polling task then emits a cancelled `signin-result`.
#[tauri::command]
pub fn account_sign_in_cancel(state: tauri::State<'_, Arc<SignInState>>) {
    state.cancel();
}

/// Open the server-issued sign-in page again, in case the automatic browser
/// launch failed. Only web URLs are accepted.
#[tauri::command]
pub fn open_sign_in_page(url: String) -> Result<(), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("refusing to open a non-web URL".to_owned());
    }
    open::that_detached(url).map_err(|error| error.to_string())
}

/// Show the settings window on the Account section (the overlay's Sign in
/// button, C8 §6).
#[tauri::command]
pub fn open_settings_account(app: tauri::AppHandle) {
    windows::show_settings(&app);
    emit_settings(
        &app,
        "reveal-section",
        serde_json::json!({ "section": "account" }),
    );
}

/// Sign out exactly like `finalclues logout`: revoke this device, delete the stored
/// refresh token, clear the cached account fields and show the signed-out
/// state.
#[tauri::command]
pub async fn account_sign_out(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SignInState>>,
) -> Result<(), String> {
    // A pending approval must not sign the account back in after the logout.
    state.cancel();
    let (mut file, config) = load_config()?;
    let session = app.try_state::<Arc<Session>>();
    let auth = match &session {
        Some(session) => Arc::clone(session.auth()),
        None => Arc::new(build_auth(&config)),
    };
    auth.logout(Some(config.account.device_id.as_str()))
        .await
        .map_err(|error| error.to_string())?;
    file.set_string("account.device_id", "")
        .map_err(|error| error.to_string())?;
    file.set_string("account.email", "")
        .map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    if let Some(session) = session {
        session.on_signed_out();
    }
    Ok(())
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
        let path = diagram_path(None, Path::new("/data/finalclues"), Path::new("/work"));
        assert_eq!(path, PathBuf::from("/data/finalclues/diagram.md"));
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
