//! Global shortcuts from the `[shortcuts]` configuration section.
//!
//! This is the Rust port of the legacy Electron `main/shortcuts.js` table. Each
//! configured action maps to a [`Command`] (the high-level intent) which is
//! either sent to the realtime connection as a frame, or applied to a window.
//! The mapping is a pure function so it is unit tested without windows.

use std::sync::Arc;

use foxai_core::config::{Config, ConfigFile};
use foxai_core::paths;
use serde_json::Value;
use tauri::{AppHandle, Manager as _};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::mapping;
use crate::session::Session;

/// A shortcut action, one per `[shortcuts]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Show/hide the overlay and diagram (`toggle_overlay`).
    ToggleOverlay,
    /// Take a screenshot (`screenshot`).
    Screenshot,
    /// Take a screenshot and continue the thread (`screenshot_continue`).
    ScreenshotContinue,
    /// Capture an error (`error_capture`).
    ErrorCapture,
    /// Switch to the next programming language (`cycle_language`).
    CycleLanguage,
    /// Show/hide the overlay (`toggle_visibility`).
    ToggleVisibility,
    /// Clear the session memory (`clear_session`).
    ClearSession,
    /// Open the settings window (`settings`).
    Settings,
    /// Start/stop listening (`toggle_voice`).
    ToggleVoice,
    /// Start/stop dictation (`dictation`).
    Dictation,
    /// Next project file (`project_next`).
    ProjectNext,
    /// Previous project file (`project_prev`).
    ProjectPrev,
    /// Parent project view (`project_parent`).
    ProjectParent,
    /// Toggle the project/single-file view (`project_toggle_mode`).
    ProjectToggleMode,
    /// Undo the last answer (`undo`).
    Undo,
    /// Scroll the overlay up (`scroll_up`).
    ScrollUp,
    /// Scroll the overlay down (`scroll_down`).
    ScrollDown,
    /// Scroll the overlay left (`scroll_left`).
    ScrollLeft,
    /// Scroll the overlay right (`scroll_right`).
    ScrollRight,
    /// Flip `ui.click_through` (`click_through`).
    ToggleClickThrough,
}

/// The high-level intent of a shortcut `[shortcuts]` entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Show/hide the overlay and diagram.
    ToggleVisibility,
    /// Take a screenshot, optionally continuing the thread.
    Screenshot {
        /// True for `screenshot_continue`.
        continue_thread: bool,
    },
    /// Capture an error from the screen.
    ErrorCapture,
    /// Clear the session memory.
    Reset,
    /// Undo the last answer.
    Undo,
    /// Page through a multi-file project answer.
    Project(String),
    /// Switch to the next programming language.
    CycleLanguage,
    /// Start/stop listening.
    ToggleVoice,
    /// Start/stop dictation.
    Dictation,
    /// Scroll the overlay by `(dx, dy)` pixels.
    Scroll {
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta.
        dy: f64,
    },
    /// Open the settings window.
    ShowSettings,
    /// Flip `ui.click_through`.
    ToggleClickThrough,
}

/// Pixels one `scroll_*` shortcut moves the overlay.
pub const SCROLL_STEP: f64 = 40.0;

/// Map a `[shortcuts]` key to its action.
pub fn action_for(name: &str) -> Option<Action> {
    Some(match name {
        "toggle_overlay" => Action::ToggleOverlay,
        "screenshot" => Action::Screenshot,
        "screenshot_continue" => Action::ScreenshotContinue,
        "error_capture" => Action::ErrorCapture,
        "cycle_language" => Action::CycleLanguage,
        "toggle_visibility" => Action::ToggleVisibility,
        "clear_session" => Action::ClearSession,
        "settings" => Action::Settings,
        "toggle_voice" => Action::ToggleVoice,
        "dictation" => Action::Dictation,
        "project_next" => Action::ProjectNext,
        "project_prev" => Action::ProjectPrev,
        "project_parent" => Action::ProjectParent,
        "project_toggle_mode" => Action::ProjectToggleMode,
        "undo" => Action::Undo,
        "scroll_up" => Action::ScrollUp,
        "scroll_down" => Action::ScrollDown,
        "scroll_left" => Action::ScrollLeft,
        "scroll_right" => Action::ScrollRight,
        "click_through" => Action::ToggleClickThrough,
        _ => return None,
    })
}

/// Map an action to its command.
pub fn command_for(action: Action) -> Command {
    match action {
        Action::ToggleOverlay | Action::ToggleVisibility => Command::ToggleVisibility,
        Action::Screenshot => Command::Screenshot {
            continue_thread: false,
        },
        Action::ScreenshotContinue => Command::Screenshot {
            continue_thread: true,
        },
        Action::ErrorCapture => Command::ErrorCapture,
        Action::CycleLanguage => Command::CycleLanguage,
        Action::ClearSession => Command::Reset,
        Action::Settings => Command::ShowSettings,
        Action::ToggleVoice => Command::ToggleVoice,
        Action::Dictation => Command::Dictation,
        Action::ProjectNext => Command::Project("next_file".to_owned()),
        Action::ProjectPrev => Command::Project("prev_file".to_owned()),
        Action::ProjectParent => Command::Project("parent".to_owned()),
        Action::ProjectToggleMode => Command::Project("toggle_mode".to_owned()),
        Action::Undo => Command::Undo,
        Action::ScrollUp => Command::Scroll {
            dx: 0.0,
            dy: -SCROLL_STEP,
        },
        Action::ScrollDown => Command::Scroll {
            dx: 0.0,
            dy: SCROLL_STEP,
        },
        Action::ScrollLeft => Command::Scroll {
            dx: -SCROLL_STEP,
            dy: 0.0,
        },
        Action::ScrollRight => Command::Scroll {
            dx: SCROLL_STEP,
            dy: 0.0,
        },
        Action::ToggleClickThrough => Command::ToggleClickThrough,
    }
}

/// The upstream frame a command produces, when it has one.
///
/// Screenshot and error commands need the capture backend (they go through
/// [`Session`]), and window/config commands stay local, so they return `None`.
pub fn command_frame(command: &Command) -> Option<Value> {
    match command {
        Command::Reset => Some(mapping::session_reset_frame()),
        Command::Undo => Some(mapping::window_undo_frame()),
        Command::Project(name) => Some(mapping::project_view_frame(name)),
        _ => None,
    }
}

/// Register every configured shortcut, replacing any previous registrations.
pub fn register(app: &AppHandle, config: &Config) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();

    for (name, accelerator) in &config.shortcuts {
        let Some(action) = action_for(name) else {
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
    match command_for(action) {
        Command::ToggleVisibility => crate::windows::toggle_overlay_and_diagram(app),
        Command::Screenshot { continue_thread } => {
            if let Some(session) = session(app) {
                session.screenshot(continue_thread);
            }
        }
        Command::ErrorCapture => {
            if let Some(session) = session(app) {
                session.capture_error();
            }
        }
        Command::Reset => {
            if let Some(session) = session(app) {
                session.clear_session();
            }
        }
        Command::Undo => {
            if let Some(session) = session(app) {
                session.undo();
            }
        }
        Command::Project(command) => {
            if let Some(session) = session(app) {
                session.project_view(&command);
            }
        }
        Command::CycleLanguage => {
            if let Some(session) = session(app) {
                session.cycle_language();
            }
        }
        Command::ToggleVoice => {
            if let Some(session) = session(app) {
                session.toggle_voice();
            }
        }
        Command::Dictation => {
            if let Some(session) = session(app) {
                session.toggle_dictation();
            }
        }
        Command::Scroll { dx, dy } => crate::windows::scroll_overlay(app, dy, dx),
        Command::ShowSettings => crate::windows::show_settings(app),
        Command::ToggleClickThrough => toggle_click_through(app),
    }
}

fn session(app: &AppHandle) -> Option<Arc<Session>> {
    match app.try_state::<Arc<Session>>() {
        Some(state) => Some(state.inner().clone()),
        None => {
            tracing::warn!("shortcut dropped: the session is not available");
            None
        }
    }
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
    fn every_config_action_maps_to_a_unique_action() {
        let names = [
            "toggle_overlay",
            "screenshot",
            "screenshot_continue",
            "error_capture",
            "cycle_language",
            "toggle_visibility",
            "clear_session",
            "settings",
            "toggle_voice",
            "dictation",
            "project_next",
            "project_prev",
            "project_parent",
            "project_toggle_mode",
            "undo",
            "scroll_up",
            "scroll_down",
            "scroll_left",
            "scroll_right",
            "click_through",
        ];
        // Every `[shortcuts]` config key the schema defines resolves.
        for name in names {
            assert!(action_for(name).is_some(), "missing action mapping: {name}");
        }
        assert_eq!(action_for("unknown"), None);

        // And the reverse: every mapped action is reachable from a config key.
        let mut actions: Vec<Action> = names.iter().filter_map(|name| action_for(name)).collect();
        actions.sort_by_key(|action| format!("{action:?}"));
        actions.dedup();
        assert_eq!(actions.len(), names.len(), "actions must be one-to-one");
    }

    #[test]
    fn actions_map_to_commands_and_frames() {
        assert_eq!(
            command_for(Action::Screenshot),
            Command::Screenshot {
                continue_thread: false
            }
        );
        assert_eq!(
            command_for(Action::ScreenshotContinue),
            Command::Screenshot {
                continue_thread: true
            }
        );
        assert_eq!(command_for(Action::ErrorCapture), Command::ErrorCapture);
        assert_eq!(command_for(Action::ClearSession), Command::Reset);
        assert_eq!(command_for(Action::Undo), Command::Undo);
        assert_eq!(command_for(Action::Settings), Command::ShowSettings);
        assert_eq!(command_for(Action::ToggleVoice), Command::ToggleVoice);
        assert_eq!(command_for(Action::Dictation), Command::Dictation);
        assert_eq!(
            command_for(Action::ProjectNext),
            Command::Project("next_file".to_owned())
        );
        assert_eq!(
            command_for(Action::ProjectPrev),
            Command::Project("prev_file".to_owned())
        );
        assert_eq!(
            command_for(Action::ProjectParent),
            Command::Project("parent".to_owned())
        );
        assert_eq!(
            command_for(Action::ProjectToggleMode),
            Command::Project("toggle_mode".to_owned())
        );
        assert_eq!(
            command_for(Action::ScrollDown),
            Command::Scroll {
                dx: 0.0,
                dy: SCROLL_STEP
            }
        );
        assert_eq!(
            command_for(Action::ScrollLeft),
            Command::Scroll {
                dx: -SCROLL_STEP,
                dy: 0.0
            }
        );
        assert_eq!(
            command_for(Action::ToggleClickThrough),
            Command::ToggleClickThrough
        );
        assert_eq!(command_for(Action::CycleLanguage), Command::CycleLanguage);
        assert_eq!(
            command_for(Action::ToggleVisibility),
            Command::ToggleVisibility
        );

        // Frame-producing commands.
        assert_eq!(
            command_frame(&Command::Reset).unwrap()["type"],
            "session.reset"
        );
        assert_eq!(
            command_frame(&Command::Undo).unwrap()["type"],
            "window.undo"
        );
        assert_eq!(
            command_frame(&Command::Project("next_file".to_owned())).unwrap()["command"],
            "next_file"
        );
        // Capture commands are executed by the session, not by a frame here.
        assert!(
            command_frame(&Command::Screenshot {
                continue_thread: true
            })
            .is_none()
        );
        assert!(command_frame(&Command::ToggleVoice).is_none());
    }
}
