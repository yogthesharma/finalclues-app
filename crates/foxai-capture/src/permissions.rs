//! macOS privacy permissions: query them, ask for them, test them.
//!
//! Microphone state comes from the audio helper, which is the process that
//! records. Screen Recording is asked through Core Graphics. macOS has no query
//! for System Audio Recording (a denied tap can simply deliver silence), so the
//! only honest check is to listen briefly and see whether sound arrives.
//!
//! These permissions are attributed to the app that launched FinalClues, which
//! is the terminal the user ran `fclues start` from, not to FinalClues itself
//! (see [`foxai_core::platform::permission_owner_name`]). The same terminal
//! keeps the permission across FinalClues updates; a different terminal app
//! needs it granted again.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

/// Where one permission stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    /// Allowed.
    Granted,
    /// Refused; only System Settings can change it.
    Denied,
    /// Never asked, so asking shows the macOS prompt.
    NotAsked,
    /// The system audio test heard nothing.
    Silent,
    /// Cannot be determined without testing.
    Unknown,
}

fn parse_word(word: &str) -> Permission {
    match word.trim() {
        "granted" => Permission::Granted,
        "denied" => Permission::Denied,
        "not-asked" => Permission::NotAsked,
        _ => Permission::Unknown,
    }
}

fn helper_word(helper: &Path, flag: &str) -> Permission {
    Command::new(helper)
        .arg(flag)
        .stdin(Stdio::null())
        .output()
        .map(|out| parse_word(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or(Permission::Unknown)
}

/// The current microphone permission. Never prompts.
pub fn microphone_status(helper: &Path) -> Permission {
    helper_word(helper, "--mic-status")
}

/// Ask for the microphone; blocks until the user answers the prompt.
pub fn request_microphone(helper: &Path) -> Permission {
    helper_word(helper, "--mic-request")
}

/// Whether the screen may be recorded. Never prompts.
pub fn screen_status() -> Permission {
    #[cfg(target_os = "macos")]
    if !objc2_core_graphics::CGPreflightScreenCaptureAccess() {
        return Permission::Denied;
    }
    Permission::Granted
}

/// Ask for Screen Recording (macOS shows its prompt once).
pub fn request_screen() -> Permission {
    #[cfg(target_os = "macos")]
    if !objc2_core_graphics::CGRequestScreenCaptureAccess() {
        return Permission::Denied;
    }
    Permission::Granted
}

/// Listen to system audio for a few seconds while something is playing.
pub fn test_system_audio(helper: &Path) -> Permission {
    // The helper stops when stdin closes, so keep the pipe open until it exits.
    let child = Command::new(helper)
        .args(["--probe", "4"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Permission::Unknown;
    };
    let stdin = child.stdin.take();
    let output = child.wait_with_output();
    drop(stdin);
    match output {
        Ok(out) => classify_probe(out.status.code(), &String::from_utf8_lossy(&out.stderr)),
        Err(_) => Permission::Unknown,
    }
}

fn classify_probe(code: Option<i32>, log: &str) -> Permission {
    let heard = log
        .split("rms=")
        .skip(1)
        .any(|rest| !rest.starts_with("0 ") && rest.starts_with(|c: char| c.is_ascii_digit()));
    match code {
        Some(2) => Permission::Denied,
        Some(0) if heard => Permission::Granted,
        Some(0) => Permission::Silent,
        _ => Permission::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_results_are_classified() {
        assert_eq!(classify_probe(Some(2), ""), Permission::Denied);
        assert_eq!(
            classify_probe(Some(0), "rms=0 s\nrms=412 s"),
            Permission::Granted
        );
        assert_eq!(
            classify_probe(Some(0), "rms=0 s\nrms=0 s"),
            Permission::Silent
        );
        assert_eq!(classify_probe(Some(1), ""), Permission::Unknown);
    }

    #[test]
    fn helper_words_are_parsed() {
        assert_eq!(parse_word("not-asked\n"), Permission::NotAsked);
        assert_eq!(parse_word("???"), Permission::Unknown);
    }
}
