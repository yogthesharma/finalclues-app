//! The Fox AI desktop application (`foxai-app`).
//!
//! A Tauri v2 GUI with three windows — `overlay` (the answer panel), `diagram`
//! and `settings` — no Node/npm build step (the UI is static HTML/JS/CSS served
//! from `ui/`). The `foxai` CLI launches this binary; `foxai start` opens the
//! overlay, `foxai settings` opens the settings window.
//!
//! Server frames (contract C3) are parsed by [`frames`], routed to windows by
//! [`router`], and delivered by [`backend`]. `--replay <file.jsonl>` feeds a
//! recorded session through the same routing path for testing.

pub mod backend;
pub mod commands;
pub mod frames;
pub mod layout;
pub mod logging;
pub mod router;
pub mod shortcuts;
pub mod watcher;
pub mod windows;

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser as _;
use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;

use crate::backend::{AppSink, Backend, DevReplayBackend};

/// Command-line arguments for `foxai-app`.
#[derive(Debug, clap::Parser)]
#[command(name = "foxai-app", about = "Fox AI desktop application")]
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
            commands::notice,
            commands::notice_accept,
            commands::get_diagram,
            commands::close_window,
            commands::resize_llm_window_for_content,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config = load_config();
            windows::create_all(&handle, &config, args.settings)?;
            windows::apply_config(&handle, &config);
            watcher::spawn(handle.clone());

            if let Some(path) = args.replay.clone() {
                let emitter = windows::TauriEmitter::shared(handle.clone());
                let sink: Arc<dyn Backend> = Arc::new(AppSink::new(emitter));
                let replay = DevReplayBackend::new(sink);
                std::thread::spawn(move || {
                    tracing::info!(file = %path.display(), "replaying recorded server frames");
                    match replay.replay_path(&path) {
                        Ok(count) => tracing::info!(count, "replay complete"),
                        Err(error) => tracing::error!(error = %error, "replay failed"),
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running foxai-app");
}
