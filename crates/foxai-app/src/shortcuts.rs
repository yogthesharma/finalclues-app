//! Global shortcuts from the `[shortcuts]` configuration section.
//!
//! `toggle_overlay` shows and hides the overlay and diagram windows;
//! `screenshot`, `error_capture` and `dictation` emit internal app events (the
//! capture/dictation job wires those up later) and are logged for now. A fixed
//! `CmdOrCtrl+Shift+I` shortcut toggles click-through independently of the
//! config file.

use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;
use serde_json::json;
use tauri::{AppHandle, Emitter as _};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Fixed accelerator that toggles click-through.
pub const CLICK_THROUGH_SHORTCUT: &str = "CmdOrCtrl+Shift+I";

/// A shortcut action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Show/hide the overlay and diagram.
    ToggleOverlay,
    /// Take a screenshot (emitted as an event).
    Screenshot,
    /// Capture an error from the screen (emitted as an event).
    ErrorCapture,
    /// Start/stop dictation (emitted as an event).
    Dictation,
    /// Flip `ui.click_through`.
    ToggleClickThrough,
}

/// Map a `[shortcuts]` key to its action.
pub fn action_for(name: &str) -> Option<Action> {
    match name {
        "toggle_overlay" => Some(Action::ToggleOverlay),
        "screenshot" => Some(Action::Screenshot),
        "error_capture" => Some(Action::ErrorCapture),
        "dictation" => Some(Action::Dictation),
        _ => None,
    }
}

/// Register every configured shortcut, replacing any previous registrations.
pub fn register(app: &AppHandle, config: &Config) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();

    for (name, action) in [
        ("toggle_overlay", Action::ToggleOverlay),
        ("screenshot", Action::Screenshot),
        ("error_capture", Action::ErrorCapture),
        ("dictation", Action::Dictation),
    ] {
        let Some(accelerator) = config.shortcuts.get(name) else {
            continue;
        };
        if accelerator.trim().is_empty() {
            continue;
        }
        if let Err(error) = register_one(app, accelerator, action) {
            tracing::warn!(
                accelerator,
                action = name,
                error,
                "could not register shortcut"
            );
        } else {
            tracing::debug!(accelerator, action = name, "shortcut registered");
        }
    }

    if let Err(error) = register_one(app, CLICK_THROUGH_SHORTCUT, Action::ToggleClickThrough) {
        tracing::warn!(
            accelerator = CLICK_THROUGH_SHORTCUT,
            error,
            "could not register shortcut"
        );
    }
}

fn register_one(app: &AppHandle, accelerator: &str, action: Action) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(accelerator, move |app, _shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            run(app, action);
        })
        .map_err(|error| error.to_string())
}

fn run(app: &AppHandle, action: Action) {
    match action {
        Action::ToggleOverlay => crate::windows::toggle_overlay_and_diagram(app),
        Action::Screenshot => emit_shortcut(app, "shortcut-screenshot"),
        Action::ErrorCapture => emit_shortcut(app, "shortcut-error-capture"),
        Action::Dictation => emit_shortcut(app, "shortcut-dictation"),
        Action::ToggleClickThrough => toggle_click_through(app),
    }
}

fn emit_shortcut(app: &AppHandle, event: &'static str) {
    if let Err(error) = app.emit(event, json!({})) {
        tracing::warn!(event, error = %error, "could not emit shortcut event");
    }
    tracing::info!(event, "global shortcut pressed");
}

/// Flip `ui.click_through` in the config file and apply it immediately.
fn toggle_click_through(app: &AppHandle) {
    let path = match paths::config_file() {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(error = %error, "could not resolve the config path");
            return;
        }
    };
    let mut file = match ConfigFile::load(&path) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(error = %error, "could not load the config");
            return;
        }
    };
    let next = file
        .get("ui.click_through")
        .map(|value| value != "true")
        .unwrap_or(true);
    if let Err(error) = file.set_bool("ui.click_through", next) {
        tracing::warn!(error = %error, "could not set ui.click_through");
        return;
    }
    if let Err(error) = file.save() {
        tracing::warn!(error = %error, "could not save the config");
        return;
    }
    crate::windows::apply_click_through(app, next);
    tracing::info!(click_through = next, "click-through toggled");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_map() {
        assert_eq!(action_for("toggle_overlay"), Some(Action::ToggleOverlay));
        assert_eq!(action_for("screenshot"), Some(Action::Screenshot));
        assert_eq!(action_for("error_capture"), Some(Action::ErrorCapture));
        assert_eq!(action_for("dictation"), Some(Action::Dictation));
        assert_eq!(action_for("unknown"), None);
    }
}
