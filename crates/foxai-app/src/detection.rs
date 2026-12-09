//! Background meeting detection (macOS).
//!
//! Every few seconds the app asks [`foxai_capture::meeting::probe`] whether the
//! microphone is in use by another process and a known meeting app is on
//! screen. When both hold and no meeting is active, it offers a prompt — it
//! never starts recording. [`CallWatcher`] keeps the per-call debounce: one
//! prompt per call, no re-prompt after Dismiss or the auto-dismiss timeout,
//! and a fresh prompt only once the call ended and another one begins.

use std::sync::Arc;
use std::time::Duration;

use tauri::Manager as _;

use crate::session::Session;

/// How often to look for a call.
const POLL_INTERVAL: Duration = Duration::from_secs(4);

/// How long a call prompt stays up before it dismisses itself.
pub const CALL_PROMPT_TTL_MS: u64 = 45_000;

/// What the watcher wants the session to do after one observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchAction {
    /// Nothing changed.
    None,
    /// A new call started: show the prompt once.
    Prompt,
    /// The prompt should disappear (call ended or timed out).
    Dismiss,
}

/// The per-call prompt state machine.
///
/// The same detected call produces exactly one [`WatchAction::Prompt`]. A
/// dismissal (user or timeout) suppresses further prompts until the call ends;
/// the call ending is the only thing that clears the debounce.
#[derive(Debug, Default)]
pub struct CallWatcher {
    active: bool,
    offered: bool,
    dismissed: bool,
    offered_at: Option<u64>,
}

impl CallWatcher {
    /// Advance the state with one probe and return what to do.
    ///
    /// `now` is Unix milliseconds; `ttl_ms` is how long the prompt may stay up.
    pub fn observe(&mut self, detected: bool, now: u64, ttl_ms: u64) -> WatchAction {
        if !detected {
            let clear = self.offered && !self.dismissed;
            self.active = false;
            self.offered = false;
            self.dismissed = false;
            self.offered_at = None;
            return if clear {
                WatchAction::Dismiss
            } else {
                WatchAction::None
            };
        }

        if !self.active {
            // A new call: forget the previous call's dismissal.
            self.active = true;
            self.offered = false;
            self.dismissed = false;
            self.offered_at = None;
        }

        if self.offered {
            let expired = !self.dismissed
                && self
                    .offered_at
                    .is_some_and(|at| now.saturating_sub(at) >= ttl_ms);
            if expired {
                self.dismissed = true;
                return WatchAction::Dismiss;
            }
            return WatchAction::None;
        }

        self.offered = true;
        self.offered_at = Some(now);
        WatchAction::Prompt
    }

    /// The user dismissed the prompt for the current call.
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    /// True while the current call has been offered already (for tests and
    /// diagnostics).
    #[cfg(test)]
    fn offered(&self) -> bool {
        self.offered
    }
}

/// Start the polling thread; it runs until the app exits.
pub fn spawn(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(POLL_INTERVAL);
            let Some(session) = app
                .try_state::<Arc<Session>>()
                .map(|state| state.inner().clone())
            else {
                continue;
            };
            let now = crate::meetings::now_millis();
            if !session.detect_calls_enabled() {
                // Disabling detection also clears any prompt that is still up.
                session.observe_call(None, now);
                continue;
            }
            if session.has_active_meeting() {
                // Keep the current call's state: ending the meeting during the
                // same call must not prompt a second time.
                continue;
            }
            let probe = foxai_capture::meeting::probe();
            let detected = foxai_capture::meeting::detected_call(
                probe.mic_in_use,
                &probe.windows,
                session.is_capturing(),
            );
            session.observe_call(detected, now);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: u64 = CALL_PROMPT_TTL_MS;

    #[test]
    fn one_prompt_per_detected_call() {
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        // Further probes during the same call never prompt again.
        assert_eq!(watcher.observe(true, 1_000, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, 10_000, TTL), WatchAction::None);
        assert!(watcher.offered());
    }

    #[test]
    fn dismissing_suppresses_the_prompt_for_the_same_call() {
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        watcher.dismiss();
        assert_eq!(watcher.observe(true, 1_000, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, 10_000, TTL), WatchAction::None);
        // The call ending clears the state; a later call may prompt again.
        assert_eq!(watcher.observe(false, 20_000, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, 21_000, TTL), WatchAction::Prompt);
    }

    #[test]
    fn the_prompt_auto_dismisses_once_after_the_ttl() {
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        assert_eq!(watcher.observe(true, TTL - 1, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, TTL, TTL), WatchAction::Dismiss);
        // It does not dismiss again or prompt again for the same call.
        assert_eq!(watcher.observe(true, TTL + 1, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, TTL * 2, TTL), WatchAction::None);
    }

    #[test]
    fn an_end_clears_a_visible_prompt_but_stays_quiet_after_a_dismissal() {
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        assert_eq!(watcher.observe(false, 1_000, TTL), WatchAction::Dismiss);
        assert_eq!(watcher.observe(false, 2_000, TTL), WatchAction::None);

        // A dismissed prompt is already gone; the call ending is silent.
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        watcher.dismiss();
        assert_eq!(watcher.observe(false, 1_000, TTL), WatchAction::None);
    }

    #[test]
    fn a_new_call_after_the_previous_one_ended_prompts_again() {
        let mut watcher = CallWatcher::default();
        assert_eq!(watcher.observe(true, 0, TTL), WatchAction::Prompt);
        watcher.dismiss();
        assert_eq!(watcher.observe(false, 1_000, TTL), WatchAction::None);
        assert_eq!(watcher.observe(true, 2_000, TTL), WatchAction::Prompt);
    }
}
