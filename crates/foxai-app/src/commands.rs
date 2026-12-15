//! Tauri commands used by the overlay and the settings window.
//!
//! Configuration reads and writes go through [`foxai_core::config`] so the
//! settings page edits exactly the same file as `finalclues config`. Account
//! status, the device login and the privacy notice use the `foxai_core`
//! auth/API clients. The overlay's own state (cards, status bar, sign-in
//! progress) lives in [`crate::overlay`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use foxai_capture::permissions::{self, Permission};
use foxai_core::api::{ApiClient, DeviceCodeRequest, DeviceTokenResponse};
use foxai_core::auth::{AuthError, AuthManager, PollTiming};
use foxai_core::balance::balance_summary;
use foxai_core::config::{Config, ConfigFile, ValueKind, key_spec, valid_keys};
use foxai_core::device_flow::{CancelToken, DeviceFlowProgress};
use foxai_core::paths;
use foxai_core::platform;
use foxai_core::token_store::{MemoryTokenStore, TokenStore, default_token_store};
use serde::Serialize;
use tauri::{Emitter as _, Manager as _};

use crate::overlay::{OverlayState, OverlayStore, SignInInfo, SignInPhase};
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
            default_token_store()
        };
    AuthManager::new(api, store)
}

/// The one in-flight device login started from the overlay or the settings
/// window.
///
/// Managed by Tauri next to [`Session`]; a new Sign in cancels any previous
/// flow, and the Cancel button cancels the current one. The user code and the
/// progress are kept in the [`OverlayStore`], so the overlay can show the flow
/// after a page reload.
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

fn emit_settings(app: &tauri::AppHandle, event: &str, payload: serde_json::Value) {
    // Settings is a view in the single overlay window now.
    if let Err(error) = app.emit_to(
        tauri::EventTarget::webview_window(windows::OVERLAY),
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
///
/// A settings change is reported to analytics (`setting_changed`, key only).
/// The two telemetry switches also take effect immediately: crash reports
/// bind/close the Sentry client, usage analytics sends `telemetry_opted_out`
/// and drops its queue when turned off (C11 §3).
#[tauri::command]
pub fn config_set(app: tauri::AppHandle, key: String, value: String) -> Result<String, String> {
    let path = config_path()?;
    let mut file = ConfigFile::load(&path).map_err(|error| error.to_string())?;
    file.set(&key, &value).map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    let saved = file.get(&key).map_err(|error| error.to_string())?;
    apply_telemetry_setting(&key, &saved);
    // The webview's Sentry client follows the crash-reports switch at once.
    if key.starts_with("telemetry.")
        && let Ok(config) = serde_json::to_value(crate::telemetry::telemetry_config())
    {
        emit_settings(&app, "telemetry-config", config);
    }
    Ok(saved)
}

/// Apply a settings change to the running telemetry clients.
fn apply_telemetry_setting(key: &str, value: &str) {
    let on = value == "true";
    match key {
        "telemetry.crash_reports" => {
            crate::telemetry::set_crash_reports(on);
            crate::telemetry::track("setting_changed", &[("setting", json_str(key))]);
        }
        "telemetry.usage_analytics" => {
            if let Some(telemetry) = crate::telemetry::get() {
                // Turning it off sends `telemetry_opted_out` once and drops the
                // queue, so the event is sent before the switch flips.
                telemetry.set_usage_analytics(on);
            }
            if on {
                crate::telemetry::track("setting_changed", &[("setting", json_str(key))]);
            }
        }
        _ => crate::telemetry::track("setting_changed", &[("setting", json_str(key))]),
    }
}

fn json_str(value: &str) -> serde_json::Value {
    serde_json::Value::String(value.to_owned())
}

/// The webview's Sentry configuration and the current telemetry switches.
#[tauri::command]
pub fn telemetry_config() -> crate::telemetry::TelemetryConfig {
    crate::telemetry::telemetry_config()
}

/// Record a catalog event from the webview (C11 §4). Unknown events and
/// properties are dropped; the UI never talks to PostHog directly.
#[tauri::command]
pub fn track(event: String, props: Option<serde_json::Value>) {
    crate::telemetry::track_value(&event, props);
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

/// The published per-mode rates for the mode button's tooltip (C7 v3).
///
/// Never fails the tooltip: a signed-out app, an older server (`404`), `401`
/// or a malformed body all fall back to "no rate text". The session caches the
/// read for five minutes and drops it when a meeting ends or a top-up is
/// detected.
#[tauri::command]
pub async fn mode_rates(
    session: tauri::State<'_, Arc<Session>>,
) -> Result<crate::rates::ModeRates, String> {
    Ok(session.mode_rates().await)
}

/// A fresh credits read for the settings account card (C7 v4).
///
/// Reads `GET /api/billing/rates` directly (no five-minute cache) so the card
/// always shows the current buckets, the plan and the derived minutes left.
/// Never fails the card: a signed-out app or an older server returns the empty
/// value and the card falls back to the `account_status` balance line.
#[tauri::command]
pub async fn credits_status(
    session: tauri::State<'_, Arc<Session>>,
) -> Result<crate::rates::ModeRates, String> {
    Ok(session.credits_status().await)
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
pub async fn notice_accept(
    app: tauri::AppHandle,
    overlay: tauri::State<'_, Arc<OverlayStore>>,
    version: i64,
) -> Result<i64, String> {
    let (mut file, config) = load_config()?;
    let auth = build_auth(&config);
    let response = auth
        .accept_notice(version)
        .await
        .map_err(|error| error.to_string())?;
    file.set_int("notice.accepted_version", response.version)
        .map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    // The notice card disappears as soon as the server-side version is stored.
    overlay.set_notice_pending(false);
    windows::emit_overlay_state(&app);
    Ok(response.version)
}

/// Start the C2 device login: open the browser at
/// `verification_uri_complete`, show the user code in the overlay (and the
/// settings window), then poll in a background task and publish the progress.
#[tauri::command]
pub async fn account_sign_in(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SignInState>>,
    overlay: tauri::State<'_, Arc<OverlayStore>>,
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
    overlay.set_sign_in(Some(SignInInfo::starting()));
    windows::show_overlay(&app);
    windows::emit_overlay_state(&app);

    let code = match auth.start_device_login(&request).await {
        Ok(code) => code,
        Err(error) => {
            overlay.set_sign_in(Some(SignInInfo::failed(&error)));
            windows::emit_overlay_state(&app);
            emit_settings(
                &app,
                "signin-result",
                serde_json::json!({ "ok": false, "error": "could not start sign in" }),
            );
            return Err("could not start sign in".to_owned());
        }
    };

    if cancel.is_cancelled() {
        overlay.set_sign_in(Some(SignInInfo::failed(&AuthError::Cancelled)));
        windows::emit_overlay_state(&app);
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

    overlay.set_sign_in(Some(SignInInfo::with_code(
        &code.user_code,
        &code.verification_uri,
        &code.verification_uri_complete,
    )));
    windows::emit_overlay_state(&app);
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
    let result_overlay = Arc::clone(overlay.inner());
    let progress_overlay = Arc::clone(&result_overlay);
    tauri::async_runtime::spawn(async move {
        let result = auth
            .wait_for_device_login_cancellable(
                &code,
                PollTiming::default(),
                &cancel,
                move |progress| {
                    let phase = match progress {
                        DeviceFlowProgress::Pending => SignInPhase::Waiting,
                        DeviceFlowProgress::SlowDown => SignInPhase::SlowDown,
                    };
                    progress_overlay.set_sign_in_phase(phase);
                    windows::emit_overlay_state(&progress_app);
                    emit_settings(
                        &progress_app,
                        "signin-status",
                        serde_json::json!({
                            "state": if matches!(phase, SignInPhase::SlowDown) {
                                "slow_down"
                            } else {
                                "waiting"
                            },
                        }),
                    );
                },
            )
            .await;

        match result {
            Ok(response) => {
                if let Err(error) = store_account(&response) {
                    tracing::warn!(error = %error, "could not store the signed-in account");
                }
                // Bind the account id to Sentry and PostHog, then report once.
                crate::telemetry::sync_identity(Some(&response.access_token));
                crate::telemetry::track("signed_in", &[]);
                // The install's first sign-in is also an onboarding step
                // (C11 §9.2), sent at most once per install.
                crate::telemetry::track_onboarding_step(crate::telemetry::ONBOARDING_SIGNED_IN);
                // Keep the live session's in-memory configuration in step so it
                // connects without waiting for a restart.
                if let Some(session) = result_app.try_state::<Arc<Session>>() {
                    if let Ok((_, config)) = load_config() {
                        session.on_config_changed(config);
                    }
                    session.invalidate_mode_rates();
                    session.request_reconnect();
                }
                result_overlay.sign_in_succeeded(&response.user.email);
                windows::emit_overlay_state(&result_app);
                emit_settings(
                    &result_app,
                    "signin-result",
                    serde_json::json!({ "ok": true, "email": response.user.email }),
                );
            }
            Err(error) => {
                let cancelled = matches!(error, AuthError::Cancelled);
                result_overlay.set_sign_in(Some(SignInInfo::failed(&error)));
                windows::emit_overlay_state(&result_app);
                // The connection loop may have been waiting on the signed-out
                // card; let it try again once the account is stored.
                if !cancelled && let Some(session) = result_app.try_state::<Arc<Session>>() {
                    session.refresh_account();
                }
                emit_settings(
                    &result_app,
                    "signin-result",
                    serde_json::json!({
                        "ok": false,
                        "cancelled": cancelled,
                        "error": error.to_string(),
                    }),
                );
            }
        }
    });

    Ok(())
}

/// Stop the device login that is polling in the background (the Cancel
/// button). The polling task then reports a cancelled sign-in.
#[tauri::command]
pub fn account_sign_in_cancel(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SignInState>>,
    overlay: tauri::State<'_, Arc<OverlayStore>>,
) {
    state.cancel();
    overlay.set_sign_in(None);
    windows::emit_overlay_state(&app);
}

/// Open a web page in the browser (the sign-in page, the privacy notice).
/// Only http(s) URLs are accepted.
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("refusing to open a non-web URL".to_owned());
    }
    open::that_detached(url).map_err(|error| error.to_string())
}

/// Sign out exactly like `finalclues logout`: revoke this device, delete the stored
/// refresh token, clear the cached account fields and show the signed-out
/// state.
#[tauri::command]
pub async fn account_sign_out(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SignInState>>,
    overlay: tauri::State<'_, Arc<OverlayStore>>,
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
    // Back to the anonymous id; a later sign-in re-identifies.
    crate::telemetry::sync_identity(None);
    file.set_string("account.device_id", "")
        .map_err(|error| error.to_string())?;
    file.set_string("account.email", "")
        .map_err(|error| error.to_string())?;
    file.save().map_err(|error| error.to_string())?;
    overlay.set_sign_in(None);
    overlay.set_account(false, "");
    windows::emit_overlay_state(&app);
    if let Some(session) = session {
        session.on_signed_out();
    }
    Ok(())
}

/// The current overlay state, for the page to render on load (an event sent
/// while the page was still loading would otherwise be lost).
#[tauri::command]
pub fn overlay_state(overlay: tauri::State<'_, Arc<OverlayStore>>) -> OverlayState {
    overlay.snapshot()
}

/// Ask the session to reconnect now (the Retry button on the offline,
/// reconnecting and problem cards).
#[tauri::command]
pub fn overlay_retry(app: tauri::AppHandle) {
    if let Some(session) = app.try_state::<Arc<Session>>() {
        session.refresh_account();
        session.request_reconnect();
    }
    windows::emit_overlay_state(&app);
}

/// Start/stop listening (the status bar's microphone button).
#[tauri::command]
pub fn overlay_toggle_voice(app: tauri::AppHandle) {
    if let Some(session) = app.try_state::<Arc<Session>>() {
        session.toggle_voice();
    }
}

/// Dismiss the capture/problem card without retrying (the user fixed the
/// permission or does not need the screenshot).
#[tauri::command]
pub fn overlay_dismiss(app: tauri::AppHandle, overlay: tauri::State<'_, Arc<OverlayStore>>) {
    overlay.set_permissions(false);
    overlay.clear_capture_card();
    windows::emit_overlay_state(&app);
}

/// Clear the session memory (the status bar's trash button).
#[tauri::command]
pub fn overlay_clear_session(app: tauri::AppHandle) {
    if let Some(session) = app.try_state::<Arc<Session>>() {
        session.clear_session();
    }
}

/// Open the settings view, optionally scrolled to a section.
#[tauri::command]
pub fn open_settings(app: tauri::AppHandle, section: Option<String>) {
    open_settings_section(&app, section.as_deref());
}

fn open_settings_section(app: &tauri::AppHandle, section: Option<&str>) {
    match section {
        Some(section) => windows::show_settings_section(app, section),
        None => windows::show_settings(app),
    }
}

/// Navigate the single window to a route (`home`, `meeting`, `settings`).
#[tauri::command]
pub fn overlay_navigate(app: tauri::AppHandle, route: String, section: Option<String>) {
    windows::navigate(
        &app,
        crate::overlay::Route::parse(&route),
        section.as_deref(),
    );
}

/// The macOS Privacy & Security pane for a permission the app needs.
pub fn privacy_settings_url(kind: &str) -> Option<&'static str> {
    match kind {
        "microphone" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        }
        "screen" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        }
        _ => None,
    }
}

/// Open the Privacy & Security pane for the denied permission.
#[tauri::command]
pub fn open_privacy_settings(kind: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let url = privacy_settings_url(&kind)
            .ok_or_else(|| format!("no privacy settings pane for `{kind}`"))?;
        open::that(url).map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Err("capture permissions are granted automatically on this platform".to_owned())
    }
}

/// The three permissions as the checklist shows them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionList {
    microphone: Permission,
    screen: Permission,
    system_audio: Permission,
    /// Human name of the app macOS asks about (the terminal FinalClues was
    /// started from), or `None` when it cannot be determined.
    permission_owner: Option<String>,
}

/// Read, ask for or test permissions. `request` names the one the user clicked.
#[tauri::command]
pub async fn permissions_check(
    app: tauri::AppHandle,
    request: Option<String>,
) -> Result<PermissionList, String> {
    let helper = app
        .try_state::<Arc<Session>>()
        .ok_or("the session is not ready")?
        .helper_path();
    tauri::async_runtime::spawn_blocking(move || {
        let mut system_audio = Permission::Unknown;
        match request.as_deref() {
            Some("microphone") => {
                permissions::request_microphone(&helper);
            }
            Some("screen") => {
                permissions::request_screen();
            }
            Some("system-audio") => system_audio = permissions::test_system_audio(&helper),
            _ => {}
        }
        let screen = permissions::screen_status();
        // The first granted Screen Recording check is an onboarding step
        // (C11 §9.2); the store makes every later poll silent.
        crate::telemetry::note_screen_permission(screen);
        PermissionList {
            microphone: permissions::microphone_status(&helper),
            screen,
            system_audio,
            permission_owner: platform::permission_owner_name(),
        }
    })
    .await
    .map_err(|error| error.to_string())
}

/// Copy to the clipboard. The overlay never has focus, so the page cannot.
#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    // Each platform's clipboard writer reads the text from stdin.
    #[cfg(target_os = "macos")]
    let program = "pbcopy";
    #[cfg(target_os = "windows")]
    let program = "clip";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let program = "xclip";

    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    child.wait().map(|_| ()).map_err(|error| error.to_string())
}

/// Quit the app (the "another device took over" card).
#[tauri::command]
pub fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

/// The page's clickable areas; everywhere else clicks pass through.
#[tauri::command]
pub fn overlay_regions(regions: Vec<[f64; 4]>) {
    crate::pointer::set_regions(regions);
}

/// Step to the next or previous section of a paged answer.
#[tauri::command]
pub fn overlay_page(
    session: tauri::State<'_, std::sync::Arc<crate::session::Session>>,
    next: bool,
) {
    session.project_view(if next { "next_file" } else { "prev_file" });
}

/// Move the overlay with the mouse.
#[tauri::command]
pub fn overlay_drag(app: tauri::AppHandle) {
    crate::pointer::start_drag(&app);
}

/// Resize the overlay window to fit the page content.
#[tauri::command]
pub fn overlay_fit(app: tauri::AppHandle, height: f64) {
    windows::fit_overlay(&app, height);
}

/// The panel sizes for the display under the cursor (compact, wide, tallest).
///
/// The page animates the panel between them and needs both widths up front: it
/// grows the transparent window to the new width before the animation and only
/// shrinks it after.
#[tauri::command]
pub fn overlay_geometry(app: tauri::AppHandle) -> windows::OverlayGeometry {
    windows::overlay_geometry(&app)
}

/// Resize the overlay window to an explicit logical size (grow first, shrink last).
#[tauri::command]
pub fn overlay_size(app: tauri::AppHandle, width: f64, height: f64) {
    windows::set_overlay_size(&app, width, height);
}

/// Hide the calling window (the overlay's hide button).
#[tauri::command]
pub fn close_window(window: tauri::WebviewWindow) {
    let _ = window.hide();
    // The overlay is hidden, so its overlay-scoped global shortcuts must go too.
    crate::shortcuts::sync_overlay(window.app_handle(), false);
}

/// Make the overlay focusable (or not) for a short text input.
///
/// The live meeting is normally non-focusable so global shortcuts keep driving
/// it; naming a folder needs the keyboard for a moment.
#[tauri::command]
pub fn overlay_focus(app: tauri::AppHandle, focusable: bool) {
    windows::set_focusable(&app, focusable);
}

/// One editable shortcut row in Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutOption {
    /// Full config key (`shortcuts.toggle_voice`).
    pub key: String,
    /// Action name.
    pub action: String,
    /// Current accelerator.
    pub accelerator: String,
    /// Human description.
    pub description: String,
}

/// Values the Settings view needs beyond `config_list`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsOptions {
    /// Answer languages offered by the Meeting group.
    pub languages: Vec<String>,
    /// Every configurable shortcut, in the app's order.
    pub shortcuts: Vec<ShortcutOption>,
}

/// The language list and the shortcut table for Settings.
#[tauri::command]
pub fn settings_options() -> Result<SettingsOptions, String> {
    let (_, config) = load_config()?;
    let shortcuts = foxai_core::config::SHORTCUTS
        .iter()
        .map(|(path, _, description)| {
            let action = foxai_core::config::shortcut_action(path).to_owned();
            ShortcutOption {
                key: (*path).to_owned(),
                accelerator: config.shortcuts.get(&action).cloned().unwrap_or_default(),
                action,
                description: (*description).to_owned(),
            }
        })
        .collect();
    Ok(SettingsOptions {
        languages: crate::mapping::PROGRAMMING_LANGUAGES
            .iter()
            .map(|language| (*language).to_owned())
            .collect(),
        shortcuts,
    })
}

/// Every meeting and folder for the home route.
#[tauri::command]
pub fn meetings_list(
    session: tauri::State<'_, Arc<Session>>,
) -> Result<crate::meetings::MeetingsView, String> {
    session.meetings_view()
}

/// Start a new meeting in `folder` (a folder id), or a quick meeting in its
/// own hidden auto folder when `folder` is `None`; clear the server session,
/// send `meeting.start` and listen.
///
/// A folder meeting whose folder has no cloud id yet gets one short create
/// attempt; when that fails it starts without a `folder_id` and the sync queue
/// reconciles the folder later.
#[tauri::command]
pub async fn meeting_start(
    session: tauri::State<'_, Arc<Session>>,
    title: Option<String>,
    folder: Option<String>,
    source_app: Option<String>,
) -> Result<crate::meetings::Meeting, String> {
    let session = session.inner().clone();
    if let Some(folder_id) = folder.as_deref().filter(|id| !id.trim().is_empty())
        && !session.memory_notice_required(folder_id)
    {
        session.prepare_folder_cloud(folder_id).await;
    }
    session.start_meeting(title, folder, source_app)
}

/// Stop listening, save the meeting and go home.
#[tauri::command]
pub fn meeting_end(session: tauri::State<'_, Arc<Session>>) {
    session.inner().clone().end_meeting();
}

/// Ask the server to switch the live meeting's mode. The page updates from the
/// server echo, not from this return value.
#[tauri::command]
pub fn meeting_set_mode(
    session: tauri::State<'_, Arc<Session>>,
    mode: String,
) -> Result<String, String> {
    let normalized = mode.trim().to_ascii_lowercase();
    if normalized != "notes" && normalized != "assist" {
        return Err("Mode must be `notes` or `assist`.".to_owned());
    }
    let mode = crate::mapping::MeetingMode::parse(&normalized);
    session
        .inner()
        .request_mode(mode)
        .map(|mode| mode.as_str().to_owned())
}

/// Toggle the live meeting between Notes and Assist (`toggle_mode` shortcut).
#[tauri::command]
pub fn meeting_toggle_mode(session: tauri::State<'_, Arc<Session>>) -> Result<String, String> {
    session
        .inner()
        .toggle_mode()
        .map(|mode| mode.as_str().to_owned())
}

/// Send a typed question (`chat.ask`). Notes mode returns `mode_notes` so the
/// page can show the switch toast instead of an error.
#[tauri::command]
pub fn meeting_ask(session: tauri::State<'_, Arc<Session>>, text: String) -> Result<(), String> {
    session.inner().ask_question(&text)
}

/// Open a saved meeting read-only.
#[tauri::command]
pub fn meeting_open(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
) -> Result<crate::meetings::Meeting, String> {
    session.open_meeting(&id)
}

/// Delete a meeting and return the refreshed home list.
#[tauri::command]
pub fn meeting_delete(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.delete_meeting(&id)
}

/// Rename a meeting.
#[tauri::command]
pub fn meeting_rename(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
    title: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.rename_meeting(&id, &title)
}

/// Move a meeting into a folder by id (`None` gives it a hidden auto folder).
#[tauri::command]
pub fn meeting_move(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
    folder: Option<String>,
) -> Result<crate::meetings::MeetingsView, String> {
    session.move_meeting(&id, folder)
}

/// Create a folder.
#[tauri::command]
pub fn folder_create(
    session: tauri::State<'_, Arc<Session>>,
    name: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.create_folder(&name)
}

/// Rename a folder by id (its meetings follow it).
#[tauri::command]
pub fn folder_rename(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
    to: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.rename_folder(&id, &to)
}

/// Delete a folder by id; its meetings get new hidden auto folders.
#[tauri::command]
pub fn folder_delete(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.delete_folder(&id)
}

/// Set the per-folder "Remember this folder's meetings" switch.
#[tauri::command]
pub fn folder_set_memory(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
    memory: bool,
) -> Result<crate::meetings::MeetingsView, String> {
    session.set_folder_memory(&id, memory)
}

/// Record "I understand" for the first-run cloud-memory notice.
#[tauri::command]
pub fn memory_notice_accept(session: tauri::State<'_, Arc<Session>>) -> Result<(), String> {
    session.acknowledge_memory_notice()
}

/// "Save as folder": name a meeting's auto folder and make it visible.
#[tauri::command]
pub fn meeting_save_as_folder(
    session: tauri::State<'_, Arc<Session>>,
    id: String,
    name: String,
) -> Result<crate::meetings::MeetingsView, String> {
    session.save_meeting_as_folder(&id, &name)
}

/// Dismiss the detected-call prompt without starting anything.
///
/// The session records the dismissal so the same call is not offered again.
#[tauri::command]
pub fn meeting_dismiss_prompt(session: tauri::State<'_, Arc<Session>>) {
    session.dismiss_call();
}

/// Keep a silent meeting going: restart the silence clock and clear the prompt.
#[tauri::command]
pub fn meeting_keep_going(session: tauri::State<'_, Arc<Session>>) {
    session.silence_keep_going();
}

/// The project folder currently shared, for the Settings row.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectStatus {
    /// True when a folder is shared (manual or for this call).
    pub active: bool,
    /// Path shortened with `~` for the user's home.
    pub path: String,
    /// Folder name.
    pub name: String,
    /// Number of source files shared.
    pub files: u32,
    /// `manual`, `series`, `detected`, or empty when nothing is shared.
    pub source: String,
}

/// The project folder currently shared.
#[tauri::command]
pub fn project_status(session: tauri::State<'_, Arc<Session>>) -> ProjectStatus {
    match session.inner().workspace_status() {
        Some((path, name, source, files)) => ProjectStatus {
            active: true,
            path: crate::session::shorten_home(&path),
            name,
            files,
            source: source.as_str().to_owned(),
        },
        None => ProjectStatus {
            active: false,
            path: String::new(),
            name: String::new(),
            files: 0,
            source: String::new(),
        },
    }
}

/// Accept the offered project folder for this call.
#[tauri::command]
pub fn share_accept(session: tauri::State<'_, Arc<Session>>) {
    session.inner().accept_share();
}

/// Dismiss the offered project folder for this call.
#[tauri::command]
pub fn share_dismiss(session: tauri::State<'_, Arc<Session>>) {
    session.inner().dismiss_share();
}

/// Pick another folder to share for this call (native picker).
#[tauri::command]
pub async fn share_pick_another(
    app: tauri::AppHandle,
    session: tauri::State<'_, Arc<Session>>,
) -> Result<(), String> {
    let session = session.inner().clone();
    if let Some(path) = choose_folder(&app).await {
        session.share_picked(&path);
    }
    Ok(())
}

/// Change the manual project folder (native picker).
#[tauri::command]
pub async fn workspace_change(
    app: tauri::AppHandle,
    session: tauri::State<'_, Arc<Session>>,
) -> Result<(), String> {
    let session = session.inner().clone();
    if let Some(path) = choose_folder(&app).await {
        session.set_manual_workspace(&path)?;
    }
    Ok(())
}

/// Stop sharing the project folder (clears the call's share, the manual
/// override and the active Series memory).
#[tauri::command]
pub fn workspace_stop(session: tauri::State<'_, Arc<Session>>) {
    session.inner().stop_sharing();
}

/// Accept the code coach's "Connect <name>? Read-only." prompt (C14 §1).
#[tauri::command]
pub fn project_connect(session: tauri::State<'_, Arc<Session>>) {
    session.inner().connect_project();
}

/// Decline the coach's prompt for this meeting (the chip stays).
#[tauri::command]
pub fn project_dismiss(session: tauri::State<'_, Arc<Session>>) {
    session.inner().dismiss_project();
}

/// The user picked a board tab (C13).
#[tauri::command]
pub fn board_select(session: tauri::State<'_, Arc<Session>>, board: String) {
    session.inner().board_select(&board);
}

/// The user clicked a design-board block (C13; `block` empty clears it).
#[tauri::command]
pub fn board_focus(session: tauri::State<'_, Arc<Session>>, block: String) {
    session.inner().board_focus(&block);
}

/// Make an archived panel item current again (C15 `panel.restore`).
#[tauri::command]
pub fn panel_restore(session: tauri::State<'_, Arc<Session>>, id: String, item: serde_json::Value) {
    session.inner().restore_panel(&id, item);
}

/// Take the same screenshot as the screenshot shortcut (C15 §2 camera button).
#[tauri::command]
pub fn camera_capture(session: tauri::State<'_, Arc<Session>>) {
    session.inner().camera_capture();
}

/// The Code tab's project tree (C15 §3), built from the synced file list.
#[tauri::command]
pub fn project_tree(session: tauri::State<'_, Arc<Session>>) -> crate::session::WorkspaceTree {
    session.inner().workspace_tree()
}

/// Open one project file in the detected editor at `line` (C15 §3).
#[tauri::command]
pub fn open_project_file(
    session: tauri::State<'_, Arc<Session>>,
    path: String,
    line: Option<u32>,
) -> Result<(), String> {
    session.inner().open_project_file(&path, line.unwrap_or(0))
}

/// The text of a shared project file for the Code tab's preview (C15 §3).
#[tauri::command]
pub fn project_file_text(
    session: tauri::State<'_, Arc<Session>>,
    path: String,
) -> Result<crate::session::ProjectFileText, String> {
    session.inner().workspace_file_text(&path)
}

/// Show the native folder picker and return the chosen path.
async fn choose_folder(app: &tauri::AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt as _;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |path| {
        let chosen = path
            .and_then(|file| file.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned());
        let _ = sender.send(chosen);
    });
    receiver.await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_panes_cover_the_two_permissions() {
        assert!(
            privacy_settings_url("microphone")
                .unwrap()
                .contains("Privacy_Microphone")
        );
        assert!(
            privacy_settings_url("screen")
                .unwrap()
                .contains("Privacy_ScreenCapture")
        );
        assert_eq!(privacy_settings_url("camera"), None);
    }
}
