//! The FinalClues desktop application (`foxai-app`).
//!
//! A Tauri v2 GUI with ONE transparent, centred window (`overlay`) that holds
//! every view: the meetings list (home), the live meeting overlay (status bar,
//! heard transcript, spoken answer, tabbed detail area) and settings. There is
//! no Node/npm build step (the UI is static HTML/JS/CSS served from `ui/`). The
//! `finalclues` CLI launches this binary; `finalclues start` opens the meetings
//! list, `finalclues settings` opens the settings view, and `finalclues listen`
//! starts (or joins) a meeting.
//!
//! Server frames (contract C3) are parsed by [`frames`], routed to windows by
//! [`router`], and delivered by [`backend`]. [`session`] owns the live realtime
//! connection, the sticky session setup, voice capture and automatic
//! screenshots; [`overlay`] holds the state the overlay renders (cards for the
//! edge states, the status bar, the in-overlay sign-in).
//! `--replay <file.jsonl>` feeds a recorded session through the same routing
//! path for testing.

pub mod action;
pub mod backend;
pub mod call_suggestions;
pub mod cloud;
pub mod coach;
pub mod commands;
pub mod detection;
pub mod frames;
pub mod git;
pub mod layout;
pub mod logging;
pub mod mapping;
pub mod meetings;
pub mod overlay;
mod pointer;
pub mod project;
pub mod rates;
pub mod router;
pub mod session;
pub mod shortcuts;
pub mod silence;
pub mod telemetry;
pub mod watcher;
pub mod windows;

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser as _;
use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;
use foxai_core::token_store::{MemoryTokenStore, TokenStore, default_token_store};
use tauri::{Emitter as _, Manager as _, WindowEvent};

use crate::backend::{AppSink, DevReplayBackend, FrameSink};
use crate::overlay::OverlayStore;
use crate::router::WindowEmitter;
use crate::session::Session;

/// Command-line arguments for `foxai-app`.
#[derive(Debug, clap::Parser)]
#[command(name = "foxai-app", about = "FinalClues desktop application")]
struct Args {
    /// Open only the settings window (development shortcut; the CLI uses
    /// --action settings so the app stays fully working).
    #[arg(long)]
    settings: bool,
    /// Perform a control request forwarded by a second launch.
    #[arg(long, value_enum, value_name = "ACTION")]
    action: Option<action::Action>,
    /// Replay recorded server frames from a JSON-lines file.
    #[arg(long, value_name = "FILE")]
    replay: Option<PathBuf>,
}

/// Load the configuration, falling back to defaults when it cannot be read.
pub(crate) fn load_config() -> Config {
    paths::config_file()
        .ok()
        .and_then(|path| ConfigFile::load(&path).ok())
        .and_then(|file| file.config().ok())
        .unwrap_or_default()
}

/// Build the auth manager with the default (file-backed, cached) token store
/// (`FOXAI_DISABLE_KEYCHAIN` switches to the in-memory store for tests/dev).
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

/// Ignore `SIGHUP` so the app survives the terminal it was started from going
/// away or being closed.
///
/// `fclues start` already puts the app in its own session on Unix; this is a
/// second line of defence for when the binary is launched directly from a shell
/// (for example `cargo run` during development), where the shell may send
/// `SIGHUP` to its jobs on exit. `SIGTERM` is left alone so `fclues stop` can
/// still terminate the app.
#[cfg(unix)]
fn ignore_sighup() {
    // SAFETY: installing `SIG_IGN` is async-signal-safe and needs no handler;
    // it only changes the disposition of `SIGHUP`.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
}

/// Run the application. Blocks until the last window is closed.
pub fn run() {
    #[cfg(unix)]
    ignore_sighup();

    let args = Args::parse();
    // Telemetry (C11) starts as early as possible. Crash reports own the
    // `tracing` layer (so `logging::init` can feed it), analytics the flush
    // loop below. Both are off when the build-time keys are empty.
    let startup_config = load_config();
    // Native crashes (C11 §8) are captured by an out-of-process minidump
    // reporter that `init_sentry` starts: it re-runs this executable, and that
    // copy never returns from `init_sentry`. Code above runs in both processes.
    let _sentry_guard = telemetry::init_sentry(&startup_config);
    let _log_guard = logging::init();
    let telemetry = telemetry::init(&startup_config);
    // Release-build check only; a normal launch has no `FOXAI_TEST_CRASH`.
    telemetry::maybe_test_crash(&startup_config);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // The CLI connects without arguments to see if we are listening.
            if argv.iter().all(String::is_empty) {
                return;
            }
            // A second launch carries a CLI control request. Without one it is
            // an ordinary launch: show the overlay (creating it if the first
            // instance was settings-only). `--settings` stays supported for
            // development.
            let action = action::from_argv(&argv)
                .or_else(|| {
                    argv.iter()
                        .any(|arg| arg == "--settings")
                        .then_some(action::Action::Settings)
                })
                .unwrap_or(action::Action::Show);
            action::perform(app, action);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::config_list,
            commands::config_set,
            commands::account_status,
            commands::mode_rates,
            commands::credits_status,
            commands::account_sign_in,
            commands::account_sign_in_cancel,
            commands::account_sign_out,
            commands::open_buy_page,
            commands::open_url,
            commands::open_settings,
            commands::open_privacy_settings,
            commands::notice,
            commands::notice_accept,
            commands::overlay_state,
            commands::overlay_retry,
            commands::overlay_toggle_voice,
            commands::overlay_clear_session,
            commands::overlay_dismiss,
            commands::quit_app,
            commands::close_window,
            commands::overlay_focus,
            commands::overlay_fit,
            commands::overlay_geometry,
            commands::overlay_size,
            commands::overlay_regions,
            commands::overlay_drag,
            commands::overlay_page,
            commands::overlay_navigate,
            commands::copy_text,
            commands::permissions_check,
            commands::settings_options,
            commands::meetings_list,
            commands::meeting_start,
            commands::meeting_end,
            commands::meeting_set_mode,
            commands::meeting_toggle_mode,
            commands::meeting_ask,
            commands::meeting_open,
            commands::meeting_delete,
            commands::meeting_rename,
            commands::meeting_move,
            commands::meeting_dismiss_prompt,
            commands::meeting_keep_going,
            commands::meeting_save_as_folder,
            commands::folder_create,
            commands::folder_rename,
            commands::folder_delete,
            commands::folder_set_memory,
            commands::memory_notice_accept,
            commands::project_status,
            commands::share_accept,
            commands::share_dismiss,
            commands::share_pick_another,
            commands::workspace_change,
            commands::workspace_stop,
            commands::project_connect,
            commands::project_dismiss,
            commands::board_select,
            commands::board_focus,
            commands::panel_restore,
            commands::camera_capture,
            commands::project_tree,
            commands::open_project_file,
            commands::project_file_text,
            commands::telemetry_config,
            commands::track,
        ])
        .on_window_event(|window, event| {
            // Retry the login/account check whenever the window is focused (the
            // settings view makes it focusable), so a login done in the terminal
            // shows up immediately.
            if matches!(event, WindowEvent::Focused(true))
                && let Err(error) = window.emit("refresh-account", serde_json::json!({}))
            {
                tracing::debug!(error = %error, "could not refresh the account view");
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            // Telemetry: the launch events and the 30-second flush loop.
            telemetry::emit_launch_events(&telemetry);
            telemetry::start_flush_loop(Arc::clone(&telemetry));

            let config = startup_config;
            // The overlay state must exist before the window is built: the
            // window's click-through mode depends on the card it shows.
            let auth = Arc::new(build_auth(&config));
            let overlay = Arc::new(OverlayStore::new(
                auth.is_logged_in(),
                &config.account.email,
                config
                    .shortcuts
                    .get("toggle_voice")
                    .map(String::as_str)
                    .unwrap_or_default(),
                config.ui.click_through,
            ));
            app.manage(Arc::clone(&overlay));

            // `--action settings` on a fresh launch deliberately creates every
            // window: the app must stay fully working for a later `start`.
            windows::create_all(&handle, &config, args.settings)?;
            windows::apply_config(&handle, &config);

            // The live session owns the realtime connection and the capture
            // backend; the windows talk to it through the managed state.
            let emitter: Arc<dyn WindowEmitter> = windows::TauriEmitter::shared(handle.clone());
            let config_path = paths::config_file().unwrap_or_else(|_| PathBuf::from("config.toml"));
            let session = Arc::new(Session::new(
                handle.clone(),
                auth,
                config,
                config_path,
                Arc::clone(&emitter),
                Arc::clone(&overlay),
            ));
            app.manage(Arc::clone(&session));
            app.manage(Arc::new(commands::SignInState::default()));

            watcher::spawn(handle.clone());
            pointer::spawn(handle.clone());
            detection::spawn(handle.clone());
            if let Err(error) = windows::setup_tray(&handle) {
                tracing::warn!(error = %error, "could not create the tray icon");
            }

            // `--action` is normally handled by the single-instance callback,
            // but a first launch can carry one too (for example `fclues
            // settings` when nothing is running).
            if let Some(action) = args.action {
                action::perform(&handle, action);
            }

            if let Some(path) = args.replay.clone() {
                // Replay goes through the same sink as the live connection,
                // including the overlay state (cards, status bar).
                let sink: Arc<dyn FrameSink> =
                    Arc::new(AppSink::new(emitter, Some(Arc::clone(&overlay))));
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
                session::spawn_coach_loop(Arc::clone(&session));
                session::spawn_cloud_loop(Arc::clone(&session));
                silence::spawn(handle.clone());
                tauri::async_runtime::spawn(session::watch_credits(Arc::clone(&session)));
                tauri::async_runtime::spawn(session::supervise(session));
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building foxai-app");

    app.run(|_app, event| {
        // Flush telemetry on the way out; both calls are best effort and
        // bounded so quitting never hangs.
        if let tauri::RunEvent::Exit = event {
            if let Some(telemetry) = telemetry::get() {
                telemetry.flush_blocking();
            }
            telemetry::flush_sentry();
        }
    });
}
