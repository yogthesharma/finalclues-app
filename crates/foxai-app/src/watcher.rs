//! Watches `config.toml` so changes are applied live.
//!
//! Editing the file by hand, or saving from the settings window, reloads the
//! configuration and re-applies opacity, click-through and shortcuts without a
//! restart.

use std::path::Path;
use std::sync::Arc;

use foxai_core::config::ConfigFile;
use foxai_core::paths;
use notify::{RecursiveMode, Watcher};
use tauri::{AppHandle, Manager as _};

/// Start a background thread that watches the configuration file.
pub fn spawn(app: AppHandle) {
    let path = match paths::config_file() {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(error = %error, "could not resolve the config path; not watching");
            return;
        }
    };
    let Some(parent) = path.parent().map(Path::to_path_buf) else {
        return;
    };

    std::thread::spawn(move || {
        // The config directory may not exist yet on a fresh install; create it
        // so the watch can be established (and the file can be written).
        if let Err(error) = std::fs::create_dir_all(&parent) {
            tracing::warn!(error = %error, dir = %parent.display(), "could not create the config dir");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |event| {
            let _ = tx.send(event);
        }) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::warn!(error = %error, "could not create the config watcher");
                return;
            }
        };
        if let Err(error) = watcher.watch(&parent, RecursiveMode::NonRecursive) {
            tracing::warn!(error = %error, dir = %parent.display(), "could not watch the config dir");
            return;
        }
        tracing::debug!(dir = %parent.display(), "watching the configuration file");

        while let Ok(event) = rx.recv() {
            match event {
                Ok(event) if touches(&event, &path) => reload_and_apply(&app),
                Ok(_) => {}
                Err(error) => tracing::warn!(error = %error, "config watcher error"),
            }
        }
    });
}

/// True when a filesystem event concerns the configuration file.
fn touches(event: &notify::Event, path: &Path) -> bool {
    event.paths.iter().any(|changed| changed == path)
}

fn reload_and_apply(app: &AppHandle) {
    let Ok(path) = paths::config_file() else {
        return;
    };
    let file = match ConfigFile::load(&path) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(error = %error, "config changed but could not be loaded");
            return;
        }
    };
    let config = match file.config() {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(error = %error, "config changed but is invalid");
            return;
        }
    };
    tracing::info!("configuration reloaded; applying");
    crate::windows::apply_config(app, &config);
    if let Some(session) = app.try_state::<Arc<crate::session::Session>>() {
        session.on_config_changed(config);
    }
}
