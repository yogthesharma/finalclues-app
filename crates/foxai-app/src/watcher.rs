//! Watches `config.toml` so changes are applied live.
//!
//! Editing the file by hand, or saving from the settings window, reloads the
//! configuration and re-applies opacity, click-through and shortcuts without a
//! restart.

use std::path::{Path, PathBuf};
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
    paths_touch_config(&event.paths, path)
}

/// True when any changed path concerns the configuration file.
///
/// An exact match is not enough: most editors and `ConfigFile::save` write a
/// temporary file and rename it over the target, so the event may name the temp
/// file (`config.toml.tmp`, `.goutputstream-…`) or only the parent directory.
/// Anything inside the config directory (or the directory itself) counts.
fn paths_touch_config(changed: &[PathBuf], config: &Path) -> bool {
    let dir = config.parent();
    changed
        .iter()
        .any(|path| path == config || path.parent() == dir || dir.is_some_and(|dir| path == dir))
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
    // Update the session's copy first: the tray menu (rebuilt by `apply_config`)
    // reads the accelerators from it, so it must see the new values.
    if let Some(session) = app.try_state::<Arc<crate::session::Session>>() {
        session.on_config_changed(config.clone());
    }
    crate::windows::apply_config(app, &config);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_events_cover_atomic_saves_and_directory_events() {
        let config = Path::new("/home/u/.config/finalclues/config.toml");

        // The exact path.
        assert!(paths_touch_config(&[config.to_path_buf()], config));
        // Atomic write-then-rename temp files in the same directory.
        assert!(paths_touch_config(
            &[PathBuf::from("/home/u/.config/finalclues/config.toml.tmp")],
            config
        ));
        assert!(paths_touch_config(
            &[PathBuf::from(
                "/home/u/.config/finalclues/.goutputstream-abc"
            )],
            config
        ));
        // A parent-directory event.
        assert!(paths_touch_config(
            &[PathBuf::from("/home/u/.config/finalclues")],
            config
        ));
        // Unrelated paths are ignored.
        assert!(!paths_touch_config(
            &[PathBuf::from("/tmp/other.toml")],
            config
        ));
        assert!(!paths_touch_config(&[], config));
    }
}
