//! Control actions sent by the `fclues` CLI through a second launch.
//!
//! The CLI finds the app binary and runs it with `--action <name>`. The Tauri
//! single-instance plugin forwards those arguments to the running instance and
//! exits the second process, so the action is performed in [`perform`] without
//! starting another app.

use std::sync::Arc;

use clap::ValueEnum as _;
use tauri::{AppHandle, Manager as _};

use crate::session::Session;
use crate::windows;

/// A control request from the CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Action {
    /// Show the answer overlay.
    Show,
    /// Hide the answer overlay.
    Hide,
    /// Start listening to the other side of the call.
    Listen,
    /// Stop listening.
    Pause,
    /// Clear the current session memory.
    Clear,
    /// Take a screenshot and ask about it.
    Screenshot,
    /// Open the settings window.
    Settings,
    /// Open the permission checklist.
    Permissions,
}

/// Find `--action <name>` (or `--action=<name>`) in a second launch's argv.
///
/// The argv includes the executable path, so it is scanned instead of being
/// parsed as the full argument list.
pub fn from_argv(argv: &[String]) -> Option<Action> {
    let mut args = argv.iter();
    while let Some(arg) = args.next() {
        if arg == "--action" {
            return args.next().and_then(|value| parse(value));
        }
        if let Some(value) = arg.strip_prefix("--action=") {
            return parse(value);
        }
    }
    None
}

fn parse(value: &str) -> Option<Action> {
    Action::from_str(value, true).ok()
}

/// Perform `action` on the running app.
pub fn perform(app: &AppHandle, action: Action) {
    match action {
        Action::Settings => windows::show_settings(app),
        Action::Hide => hide_windows(app),
        Action::Show => {
            // The first instance may have been launched with `--settings` (or
            // by an older CLI), in which case the overlay does not exist yet.
            let config = crate::load_config();
            if let Err(error) = windows::create_all(app, &config, false) {
                tracing::warn!(error = %error, "could not create windows for `show`");
            }
            windows::show_overlay(app);
        }
        Action::Listen => with_session(app, |session| session.start_voice()),
        Action::Pause => with_session(app, |session| session.stop_voice()),
        Action::Clear => with_session(app, |session| session.clear_session()),
        Action::Permissions => with_session(app, |session| session.show_permissions()),
        Action::Screenshot => with_session(app, |session| session.screenshot(false)),
    }
}

fn hide_windows(app: &AppHandle) {
    windows::hide_overlay(app);
}

fn with_session(app: &AppHandle, action: impl FnOnce(&Arc<Session>)) {
    match app.try_state::<Arc<Session>>() {
        Some(session) => action(session.inner()),
        None => tracing::warn!("control action ignored: the session is not ready"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn action_flags_are_parsed_from_a_second_launch() {
        assert_eq!(
            from_argv(&argv(&["/usr/bin/foxai-app", "--action", "show"])),
            Some(Action::Show)
        );
        assert_eq!(
            from_argv(&argv(&["/usr/bin/foxai-app", "--action=listen"])),
            Some(Action::Listen)
        );
        assert_eq!(
            from_argv(&argv(&["/usr/bin/foxai-app", "--action", "SCREENSHOT"])),
            Some(Action::Screenshot)
        );
    }

    #[test]
    fn missing_or_unknown_actions_are_ignored() {
        assert_eq!(from_argv(&argv(&["/usr/bin/foxai-app"])), None);
        assert_eq!(from_argv(&argv(&["/usr/bin/foxai-app", "--action"])), None);
        assert_eq!(
            from_argv(&argv(&["/usr/bin/foxai-app", "--action", "nope"])),
            None
        );
    }
}
