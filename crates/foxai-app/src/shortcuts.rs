//! Global shortcuts from the `[shortcuts]` configuration section.
//!
//! This is the Rust port of the legacy Electron `main/shortcuts.js` table. Each
//! configured action maps to a [`Command`] (the high-level intent) which is
//! either sent to the realtime connection as a frame, or applied to a window.
//! The mapping is a pure function so it is unit tested without windows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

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
    /// Show/hide the overlay (`toggle_overlay`).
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
    /// Show the previous version of the shown code item (`version_prev`).
    VersionPrev,
    /// Show the next version of the shown code item (`version_next`).
    VersionNext,
    /// Show the previous file or snippet (`item_prev`).
    ItemPrev,
    /// Show the next file or snippet (`item_next`).
    ItemNext,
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
    /// `confirm`.
    Confirm,
    /// `dismiss`.
    Dismiss,
    /// `copy`.
    Copy,
    /// `permissions`.
    Permissions,
    /// `help`.
    Help,
    /// `quit`.
    Quit,
    /// Select the next tab of the overlay's detail area (`cycle_tabs`).
    CycleTabs,
    /// Switch the live meeting between Notes and Assist (`toggle_mode`).
    ToggleMode,
}

/// The high-level intent of a shortcut `[shortcuts]` entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Show/hide the overlay.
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
    /// An action the overlay page performs (confirm, dismiss, copy, help).
    Page(&'static str),
    /// Open the permission checklist.
    Permissions,
    /// Quit the app.
    Quit,
    /// Select the next tab of the overlay's detail area (the overlay may be
    /// click-through, so the tabs need a global shortcut).
    CycleTabs,
    /// Switch the live meeting between Notes and Assist.
    ToggleMode,
}

/// Pixels one `scroll_*` shortcut moves the overlay.
pub const SCROLL_STEP: f64 = 40.0;

/// True for the actions registered for the whole life of the app.
///
/// Everything else is *overlay-scoped*: registered only while the overlay is
/// visible, so its accelerator is left to the frontmost app otherwise. Only
/// `toggle_overlay`, `toggle_voice` and `screenshot` are always on.
pub fn is_always_on(action: Action) -> bool {
    matches!(
        action,
        Action::ToggleOverlay | Action::ToggleVoice | Action::Screenshot
    )
}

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
        "version_prev" => Action::VersionPrev,
        "version_next" => Action::VersionNext,
        "item_prev" => Action::ItemPrev,
        "item_next" => Action::ItemNext,
        "undo" => Action::Undo,
        "scroll_up" => Action::ScrollUp,
        "scroll_down" => Action::ScrollDown,
        "scroll_left" => Action::ScrollLeft,
        "scroll_right" => Action::ScrollRight,
        "click_through" => Action::ToggleClickThrough,
        "cycle_tabs" => Action::CycleTabs,
        "toggle_mode" => Action::ToggleMode,
        "confirm" => Action::Confirm,
        "dismiss" => Action::Dismiss,
        "copy" => Action::Copy,
        "permissions" => Action::Permissions,
        "help" => Action::Help,
        "quit" => Action::Quit,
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
        // The overlay's Code tab pages through the items and their versions
        // itself, so these travel as page commands (like `copy` and `help`).
        Action::VersionPrev => Command::Page("version_prev"),
        Action::VersionNext => Command::Page("version_next"),
        Action::ItemPrev => Command::Page("item_prev"),
        Action::ItemNext => Command::Page("item_next"),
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
        Action::CycleTabs => Command::CycleTabs,
        Action::ToggleMode => Command::ToggleMode,
        Action::Confirm => Command::Page("confirm"),
        Action::Dismiss => Command::Page("dismiss"),
        Action::Copy => Command::Page("copy"),
        Action::Help => Command::Page("help"),
        Action::Permissions => Command::Permissions,
        Action::Quit => Command::Quit,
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

/// The configured shortcuts in registration order, skipping unknown actions
/// and empty accelerators.
pub fn shortcut_plan(config: &Config) -> Vec<(String, String, Action)> {
    config
        .shortcuts
        .iter()
        .filter_map(|(name, accelerator)| {
            let action = action_for(name)?;
            if accelerator.trim().is_empty() {
                return None;
            }
            Some((name.clone(), accelerator.trim().to_owned(), action))
        })
        .collect()
}

/// Accelerators configured for more than one action, with every action name.
///
/// Registering the same accelerator twice would silently break one of the two
/// actions, so [`register`] keeps the first (BTreeMap order) and logs the rest.
pub fn conflicting_shortcuts(config: &Config) -> Vec<(String, Vec<String>)> {
    conflicts(&shortcut_plan(config))
}

/// The accelerators used by more than one action in `plan`.
fn conflicts(plan: &[(String, String, Action)]) -> Vec<(String, Vec<String>)> {
    let mut by_accelerator: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, accelerator, _) in plan {
        by_accelerator
            .entry(accelerator.to_ascii_lowercase())
            .or_default()
            .push(name.clone());
    }
    by_accelerator
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .collect()
}

/// The shortcuts to register for `plan`, given the overlay's visibility.
///
/// Always-on actions ([`is_always_on`]) are kept whether or not the overlay is
/// visible; the overlay-scoped ones are included only while it is. The first
/// action wins for a duplicated accelerator, matching [`conflicting_shortcuts`].
pub fn registrations(
    plan: &[(String, String, Action)],
    visible: bool,
) -> Vec<(String, String, Action)> {
    let mut seen = BTreeSet::new();
    plan.iter()
        .filter(|(_, _, action)| visible || is_always_on(*action))
        .filter(|(_, accelerator, _)| seen.insert(accelerator.to_ascii_lowercase()))
        .cloned()
        .collect()
}

/// The shortcut plan last applied from the configuration.
///
/// [`sync_overlay`] re-registers the overlay-scoped shortcuts when the overlay
/// shows, without re-reading `config.toml`; it needs the plan [`register`]
/// computed from it.
static PLAN: Mutex<Vec<(String, String, Action)>> = Mutex::new(Vec::new());

/// Whether the overlay was visible at the last registration, so a redundant
/// show/hide does not re-register every shortcut.
static VISIBLE: AtomicBool = AtomicBool::new(false);

/// Register the configured shortcuts, matching the overlay's current visibility.
///
/// Always-on actions are registered whether or not the overlay is visible; the
/// overlay-scoped ones only while it is. Called at startup and on every config
/// reload (see [`crate::windows::apply_config`]).
pub fn register(app: &AppHandle, config: &Config) {
    let plan = shortcut_plan(config);
    *PLAN.lock().expect("shortcut plan mutex is not poisoned") = plan.clone();
    let visible = crate::windows::is_overlay_visible(app);
    VISIBLE.store(visible, Ordering::SeqCst);
    reconcile(app, &plan, visible);
}

/// Register or drop the overlay-scoped shortcuts after the overlay shows or
/// hides. A no-op when the visibility has not changed.
pub fn sync_overlay(app: &AppHandle, visible: bool) {
    if VISIBLE.swap(visible, Ordering::SeqCst) == visible {
        return;
    }
    let plan = PLAN
        .lock()
        .expect("shortcut plan mutex is not poisoned")
        .clone();
    reconcile(app, &plan, visible);
}

/// Replace every registration with the ones that match `visible`.
fn reconcile(app: &AppHandle, plan: &[(String, String, Action)], visible: bool) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();

    for (accelerator, actions) in conflicts(plan) {
        tracing::warn!(
            accelerator,
            actions = ?actions,
            "shortcut accelerator is configured more than once; keeping the first"
        );
    }

    for (name, accelerator, action) in registrations(plan, visible) {
        if let Err(error) = register_one(app, &accelerator, action, &name) {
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

fn register_one(
    app: &AppHandle,
    accelerator: &str,
    action: Action,
    name: &str,
) -> Result<(), String> {
    let chord = accelerator.to_owned();
    let name = name.to_owned();
    app.global_shortcut()
        .on_shortcut(accelerator, move |app, _shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            run(app, action, &chord, &name);
        })
        .map_err(|error| error.to_string())
}

fn run(app: &AppHandle, action: Action, chord: &str, name: &str) {
    // The shortcut's action name only, never what it did (C11 §4).
    crate::telemetry::track("shortcut_used", &[("shortcut", serde_json::json!(name))]);
    // A tray item and its global shortcut share a chord; macOS buffers the
    // shortcut while the menu is open, so the duplicate half is dropped here.
    // Scroll and the other repeatable commands are never guarded.
    match command_for(action) {
        Command::ToggleVisibility => {
            if crate::windows::should_skip_chord(chord) {
                return;
            }
            crate::windows::toggle_overlay(app);
        }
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
            if crate::windows::should_skip_chord(chord) {
                return;
            }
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
        Command::ToggleClickThrough => {
            if crate::windows::should_skip_chord(chord) {
                return;
            }
            toggle_click_through(app);
        }
        Command::CycleTabs => crate::windows::cycle_overlay_tab(app),
        Command::ToggleMode => {
            if let Some(session) = session(app)
                && let Err(error) = session.toggle_mode()
            {
                tracing::info!(error, "meeting mode not switched");
            }
        }
        Command::Page(name) => {
            if name == "help" && crate::windows::should_skip_chord(chord) {
                return;
            }
            crate::windows::overlay_command(app, name);
        }
        Command::Permissions => {
            if let Some(session) = session(app) {
                session.show_permissions();
            }
        }
        Command::Quit => app.exit(0),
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
pub fn toggle_click_through(app: &AppHandle) {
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
            "version_prev",
            "version_next",
            "item_prev",
            "item_next",
            "undo",
            "scroll_up",
            "scroll_down",
            "scroll_left",
            "scroll_right",
            "click_through",
            "cycle_tabs",
            "toggle_mode",
            "confirm",
            "dismiss",
            "copy",
            "permissions",
            "help",
            "quit",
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
    fn conflicting_accelerators_are_detected() {
        let mut config = Config::default();
        assert!(conflicting_shortcuts(&config).is_empty());
        assert!(
            shortcut_plan(&config)
                .iter()
                .any(|(name, accelerator, action)| name == "toggle_mode"
                    && accelerator == "Ctrl+Alt+A"
                    && *action == Action::ToggleMode)
        );

        // Two actions on one accelerator: the first is kept, the conflict is
        // reported so the registration loop can skip the duplicate.
        config
            .shortcuts
            .insert("toggle_mode".to_owned(), "Ctrl+Alt+R".to_owned());
        let conflicts = conflicting_shortcuts(&config);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, "ctrl+alt+r");
        assert!(
            conflicts[0].1.contains(&"toggle_mode".to_owned())
                && conflicts[0].1.contains(&"toggle_voice".to_owned())
        );

        // An unknown action or an empty accelerator never registers.
        config
            .shortcuts
            .insert("not_real".to_owned(), "Ctrl+Alt+9".to_owned());
        config.shortcuts.insert("copy".to_owned(), "   ".to_owned());
        let plan = shortcut_plan(&config);
        assert!(!plan.iter().any(|(name, _, _)| name == "not_real"));
        assert!(!plan.iter().any(|(name, _, _)| name == "copy"));
    }

    #[test]
    fn only_toggle_overlay_voice_and_screenshot_are_always_on() {
        let always_on = [
            Action::ToggleOverlay,
            Action::ToggleVoice,
            Action::Screenshot,
        ];
        let every_action = [
            Action::ToggleOverlay,
            Action::Screenshot,
            Action::ScreenshotContinue,
            Action::ErrorCapture,
            Action::CycleLanguage,
            Action::ToggleVisibility,
            Action::ClearSession,
            Action::Settings,
            Action::ToggleVoice,
            Action::Dictation,
            Action::ProjectNext,
            Action::ProjectPrev,
            Action::ProjectParent,
            Action::ProjectToggleMode,
            Action::VersionPrev,
            Action::VersionNext,
            Action::ItemPrev,
            Action::ItemNext,
            Action::Undo,
            Action::ScrollUp,
            Action::ScrollDown,
            Action::ScrollLeft,
            Action::ScrollRight,
            Action::ToggleClickThrough,
            Action::CycleTabs,
            Action::ToggleMode,
            Action::Confirm,
            Action::Dismiss,
            Action::Copy,
            Action::Permissions,
            Action::Help,
            Action::Quit,
        ];
        for action in every_action {
            assert_eq!(
                is_always_on(action),
                always_on.contains(&action),
                "wrong tier for {action:?}"
            );
        }
    }

    #[test]
    fn registrations_follow_the_overlay_visibility() {
        let config = Config::default();
        let plan = shortcut_plan(&config);

        // Hidden: only the always-on tier is registered.
        let hidden = registrations(&plan, false);
        assert_eq!(hidden.len(), 3);
        assert!(hidden.iter().all(|(_, _, action)| is_always_on(*action)));
        let hidden_names: Vec<&str> = hidden.iter().map(|(name, _, _)| name.as_str()).collect();
        assert!(hidden_names.contains(&"toggle_overlay"));
        assert!(hidden_names.contains(&"toggle_voice"));
        assert!(hidden_names.contains(&"screenshot"));

        // Visible: everything, one registration per accelerator.
        let visible = registrations(&plan, true);
        assert_eq!(visible.len(), plan.len());
        assert!(visible.iter().any(|(name, _, _)| name == "toggle_mode"));
        for entry in &hidden {
            assert!(visible.contains(entry), "hidden tier must be a subset");
        }
    }

    #[test]
    fn registrations_keep_the_first_action_per_accelerator() {
        let plan = vec![
            ("a".to_owned(), "Ctrl+Alt+R".to_owned(), Action::ToggleVoice),
            ("b".to_owned(), "ctrl+alt+r".to_owned(), Action::ToggleMode),
        ];
        let registered = registrations(&plan, true);
        assert_eq!(
            registered.len(),
            1,
            "a duplicate accelerator registers once"
        );
        assert_eq!(registered[0].2, Action::ToggleVoice, "the first wins");

        // A pair of duplicate overlay-scoped actions registers nothing hidden.
        let scoped = vec![
            ("a".to_owned(), "Ctrl+Alt+Z".to_owned(), Action::Undo),
            (
                "b".to_owned(),
                "Ctrl+Alt+Z".to_owned(),
                Action::ToggleClickThrough,
            ),
        ];
        assert!(registrations(&scoped, false).is_empty());
        assert_eq!(registrations(&scoped, true).len(), 1);
    }

    #[test]
    fn every_default_accelerator_parses() {
        use std::str::FromStr as _;
        use tauri_plugin_global_shortcut::Shortcut;

        for (path, accelerator, _) in foxai_core::config::SHORTCUTS {
            assert!(
                Shortcut::from_str(accelerator).is_ok(),
                "{path} has an accelerator the global-shortcut parser rejects: {accelerator}"
            );
        }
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
        // Item and version paging travels to the page like `copy`/`help`.
        assert_eq!(
            command_for(Action::VersionPrev),
            Command::Page("version_prev")
        );
        assert_eq!(
            command_for(Action::VersionNext),
            Command::Page("version_next")
        );
        assert_eq!(command_for(Action::ItemPrev), Command::Page("item_prev"));
        assert_eq!(command_for(Action::ItemNext), Command::Page("item_next"));
        assert!(command_frame(&Command::Page("version_next")).is_none());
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
        assert_eq!(command_for(Action::CycleTabs), Command::CycleTabs);
        assert_eq!(command_for(Action::ToggleMode), Command::ToggleMode);
        assert!(command_frame(&Command::ToggleMode).is_none());
        assert!(command_frame(&Command::CycleTabs).is_none());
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
