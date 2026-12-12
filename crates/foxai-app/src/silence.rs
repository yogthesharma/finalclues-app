//! Silence tracking during a live meeting.
//!
//! While a meeting is listening, the app remembers the last time any speech
//! activity arrived. After `meeting.silence_prompt_minutes` of silence it
//! offers to end the meeting (a `CallPrompt` with source `silence`); after
//! `meeting.silence_end_minutes` it ends the meeting on its own. Any new speech
//! dismisses the prompt and restarts the clock.
//!
//! [`SilenceWatcher`] is a pure state machine driven by an injected `now` (Unix
//! milliseconds), so the thresholds are unit tested without sleeping; the
//! polling loop lives in [`spawn`].

use std::time::Duration;

use tauri::Manager as _;

use crate::session::Session;

/// How often the silence clock is checked. The thresholds are whole minutes, so
/// a few seconds of slack is invisible to the user.
pub const TICK: Duration = Duration::from_secs(5);

/// What the session should do after one silence tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilenceAction {
    /// Nothing changed.
    None,
    /// The silence prompt should be shown.
    Prompt,
    /// The silence prompt should be cleared (the meeting ended or paused).
    Dismiss,
    /// The meeting should be ended automatically.
    End,
}

/// The per-meeting silence clock.
///
/// `last_speech` is the last time speech activity was seen; a meeting that just
/// started adopts `now` on its first tick, so the clock starts when listening
/// begins. `prompted` is true while the prompt is up, so one silence interval
/// produces exactly one prompt.
#[derive(Debug, Default)]
pub struct SilenceWatcher {
    prompted: bool,
    last_speech: Option<u64>,
}

impl SilenceWatcher {
    /// Record speech activity at `now`. Returns `true` when a prompt was up, so
    /// the caller knows to dismiss it.
    pub fn speech(&mut self, now: u64) -> bool {
        let was_prompted = self.prompted;
        self.prompted = false;
        self.last_speech = Some(now);
        was_prompted
    }

    /// The user chose "Keep going": dismiss the prompt and restart the clock.
    pub fn keep_going(&mut self, now: u64) {
        self.prompted = false;
        self.last_speech = Some(now);
    }

    /// Advance the clock with one tick and return what to do.
    ///
    /// `prompt_ms` / `end_ms` are the two thresholds in milliseconds; `0`
    /// disables the prompt or the automatic end respectively.
    pub fn observe(
        &mut self,
        active: bool,
        now: u64,
        prompt_ms: u64,
        end_ms: u64,
    ) -> SilenceAction {
        if !active {
            self.last_speech = None;
            let was_prompted = self.prompted;
            self.prompted = false;
            return if was_prompted {
                SilenceAction::Dismiss
            } else {
                SilenceAction::None
            };
        }

        let since = now.saturating_sub(*self.last_speech.get_or_insert(now));
        if end_ms > 0 && since >= end_ms {
            self.prompted = false;
            self.last_speech = None;
            return SilenceAction::End;
        }
        if prompt_ms > 0 && since >= prompt_ms && !self.prompted {
            self.prompted = true;
            return SilenceAction::Prompt;
        }
        SilenceAction::None
    }
}

/// Start the polling thread; it runs until the app exits.
pub fn spawn(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK);
            let Some(session) = app
                .try_state::<std::sync::Arc<Session>>()
                .map(|state| state.inner().clone())
            else {
                continue;
            };
            session.tick_silence(crate::meetings::now_millis());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn a_prompt_comes_once_after_the_prompt_threshold() {
        let mut watcher = SilenceWatcher::default();
        // The first tick adopts `now`: nothing is silent yet.
        assert_eq!(
            watcher.observe(true, 0, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN - 1, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
        // Exactly one prompt per silence interval.
        assert_eq!(
            watcher.observe(true, 5 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
    }

    #[test]
    fn the_meeting_ends_after_the_end_threshold() {
        let mut watcher = SilenceWatcher::default();
        assert_eq!(
            watcher.observe(true, 0, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
        assert_eq!(
            watcher.observe(true, 10 * MIN - 1, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 10 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::End
        );
        // A meeting that ended is quiet until it becomes active again.
        assert_eq!(
            watcher.observe(true, 12 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
    }

    #[test]
    fn speech_dismisses_the_prompt_and_restarts_the_clock() {
        let mut watcher = SilenceWatcher::default();
        assert_eq!(
            watcher.observe(true, 0, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
        // Speech dismisses the prompt (the return value tells the caller).
        assert!(watcher.speech(4 * MIN));
        // The clock restarted, so the next prompt needs another interval.
        assert_eq!(
            watcher.observe(true, 5 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 7 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
    }

    #[test]
    fn keep_going_restarts_the_clock_without_leaving_a_pending_prompt() {
        let mut watcher = SilenceWatcher::default();
        assert_eq!(
            watcher.observe(true, 0, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
        watcher.keep_going(3 * MIN + 5_000);
        // Keep going cleared the pending prompt: pausing does not report a
        // dismissal for a prompt that is already gone.
        assert_eq!(
            watcher.observe(false, 3 * MIN + 6_000, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        // Re-activating starts a fresh clock, so the next prompt needs a full
        // interval from that point.
        assert_eq!(
            watcher.observe(true, 4 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 7 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
    }

    #[test]
    fn pausing_dismisses_a_visible_prompt_and_resets_the_clock() {
        let mut watcher = SilenceWatcher::default();
        assert_eq!(
            watcher.observe(true, 0, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        assert_eq!(
            watcher.observe(true, 3 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Prompt
        );
        // Not active (paused or no meeting): the prompt goes, the clock resets.
        assert_eq!(
            watcher.observe(false, 4 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::Dismiss
        );
        assert_eq!(
            watcher.observe(false, 5 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
        // A new active spell starts fresh.
        assert_eq!(
            watcher.observe(true, 6 * MIN, 3 * MIN, 10 * MIN),
            SilenceAction::None
        );
    }

    #[test]
    fn zero_thresholds_disable_the_prompt_and_the_end() {
        let mut watcher = SilenceWatcher::default();
        assert_eq!(watcher.observe(true, 0, 0, 0), SilenceAction::None);
        assert_eq!(watcher.observe(true, 60 * MIN, 0, 0), SilenceAction::None);

        // Prompt off, end on: the meeting still ends, with no prompt first.
        let mut end_only = SilenceWatcher::default();
        assert_eq!(end_only.observe(true, 0, 0, 10 * MIN), SilenceAction::None);
        assert_eq!(
            end_only.observe(true, 10 * MIN, 0, 10 * MIN),
            SilenceAction::End
        );

        // Prompt on, end off: it prompts but never ends.
        let mut prompt_only = SilenceWatcher::default();
        assert_eq!(
            prompt_only.observe(true, 0, 3 * MIN, 0),
            SilenceAction::None
        );
        assert_eq!(
            prompt_only.observe(true, 3 * MIN, 3 * MIN, 0),
            SilenceAction::Prompt
        );
        assert_eq!(
            prompt_only.observe(true, 60 * MIN, 3 * MIN, 0),
            SilenceAction::None
        );
    }
}
