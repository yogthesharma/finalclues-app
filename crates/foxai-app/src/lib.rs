//! The FinalClues desktop application (`foxai-app`).
//!
//! A Tauri v2 GUI with three windows — `overlay` (the answer panel), `diagram`
//! and `settings` — no Node/npm build step (the UI is static HTML/JS/CSS served
//! from `ui/`). The `finalclues` CLI launches this binary; `finalclues start` opens the
//! overlay, `finalclues settings` opens the settings window.
//!
//! Server frames (contract C3) are parsed by [`frames`], routed to windows by
//! [`router`], and delivered by [`backend`]. [`session`] owns the live realtime
//! connection, the sticky session setup, voice capture and automatic
//! screenshots. `--replay <file.jsonl>` feeds a recorded session through the
//! same routing path for testing.

pub mod backend;
pub mod commands;
pub mod frames;
pub mod layout;
pub mod logging;
pub mod mapping;
pub mod router;
pub mod session;
pub mod shortcuts;
pub mod watcher;
pub mod windows;

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser as _;
use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;
use foxai_core::token_store::{KeyringTokenStore, MemoryTokenStore, TokenStore};
use tauri::{Emitter as _, Manager as _, WindowEvent};

use crate::backend::{AppSink, DevReplayBackend, FrameSink};
use crate::router::WindowEmitter;
use crate::session::Session;

/// Command-line arguments for `foxai-app`.
#[derive(Debug, clap::Parser)]
#[command(name = "foxai-app", about = "FinalClues desktop application")]
struct Args {
    /// Open only the settings window.
    #[arg(long)]
    settings: bool,
    /// Replay recorded server frames from a JSON-lines file.
    #[arg(long, value_name = "FILE")]
    replay: Option<PathBuf>,
}

/// Load the configuration, falling back to defaults when it cannot be read.
fn load_config() -> Config {
    paths::config_file()
        .ok()
        .and_then(|path| ConfigFile::load(&path).ok())
        .and_then(|file| file.config().ok())
        .unwrap_or_default()
}

/// Build the auth manager with the keychain token store (`FOXAI_DISABLE_KEYCHAIN`
/// switches to the in-memory store for tests/dev).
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

/// Run the application. Blocks until the last window is closed.
pub fn run() {
    let args = Args::parse();
    let _log_guard = logging::init();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch focuses the existing app; `--settings` opens the
            // settings window on top.
            if argv.iter().any(|arg| arg == "--settings") {
                windows::show_settings(app);
            } else {
                // If the first instance was started with `--settings` (so the
                // overlay/diagram were never created), create them now. This
                // is a no-op when the windows already exist.
                let config = load_config();
                if let Err(error) = windows::create_all(app, &config, false) {
                    tracing::warn!(error = %error, "could not create windows for the second launch");
                }
                windows::show_overlay(app);
            }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::config_list,
            commands::config_set,
            commands::account_status,
            commands::account_sign_in,
            commands::account_sign_in_cancel,
            commands::account_sign_out,
            commands::open_buy_page,
            commands::open_sign_in_page,
            commands::open_settings_account,
            commands::notice,
            commands::notice_accept,
            commands::get_diagram,
            commands::close_window,
            commands::resize_llm_window_for_content,
        ])
        .on_window_event(|window, event| {
            // Retry the login/account check whenever the settings window is
            // focused, so a login done in the terminal shows up immediately.
            if window.label() == windows::SETTINGS
                && matches!(event, WindowEvent::Focused(true))
                && let Err(error) = window.emit("refresh-account", serde_json::json!({}))
            {
                tracing::debug!(error = %error, "could not refresh the account view");
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config = load_config();
            windows::create_all(&handle, &config, args.settings)?;
            windows::apply_config(&handle, &config);

            // The live session owns the realtime connection and the capture
            // backend; the windows talk to it through the managed state.
            let emitter: Arc<dyn WindowEmitter> = windows::TauriEmitter::shared(handle.clone());
            let auth = Arc::new(build_auth(&config));
            let config_path = paths::config_file().unwrap_or_else(|_| PathBuf::from("config.toml"));
            let session = Arc::new(Session::new(
                handle.clone(),
                auth,
                config,
                config_path,
                Arc::clone(&emitter),
            ));
            app.manage(Arc::clone(&session));
            app.manage(Arc::new(commands::SignInState::default()));

            watcher::spawn(handle.clone());
            if let Err(error) = windows::setup_tray(&handle) {
                tracing::warn!(error = %error, "could not create the tray icon");
            }

            if let Some(path) = args.replay.clone() {
                let sink: Arc<dyn FrameSink> = Arc::new(AppSink::new(emitter));
                let replay = DevReplayBackend::new(sink);
                std::thread::spawn(move || {
                    tracing::info!(file = %path.display(), "replaying recorded server frames");
                    match replay.replay_path(&path) {
                        Ok(count) => tracing::info!(count, "replay complete"),
                        Err(error) => tracing::error!(error = %error, "replay failed"),
                    }
                });
            } else {
                session::spawn_workspace_loop(Arc::clone(&session));
                tauri::async_runtime::spawn(session::supervise(session));
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running foxai-app");
}
