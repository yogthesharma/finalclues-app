//! The on-device side of the code coach (C14): project prompts, screen change
//! detection, git debounce and the auto-capture rate limits.
//!
//! Nothing here uploads anything: the screen detector compares a 64×40
//! grayscale thumbnail on this machine and only decides *whether* to take a
//! normal screenshot. The pure decision logic is unit tested; [`crate::session`]
//! wires it to capture, the connection and the overlay.

use std::collections::{BTreeSet, VecDeque};

use foxai_capture::mean_absolute_difference;

/// How often project detection runs during a meeting (C14 §1: every 4 s).
pub const PROJECT_POLL_SECS: u64 = 4;

/// A working-tree change must stay unchanged this long before it is sent
/// (C14 §3: debounce 2 s).
pub const DIFF_DEBOUNCE_MS: u64 = 2_000;

/// The smallest gap between two automatic coaching screenshots (C14 §6).
pub const SCREEN_MIN_GAP_MS: u64 = 8_000;

/// How many automatic coaching screenshots may be sent per hour (C14 §6).
pub const SCREEN_MAX_PER_HOUR: usize = 120;

/// One hour in milliseconds, for the per-hour capture window.
pub const HOUR_MS: u64 = 60 * 60 * 1_000;

/// How different (mean absolute luminance difference, 0–255) a thumbnail must
/// be from the last sent frame before a screenshot is taken.
pub const SCREEN_CHANGE_THRESHOLD: f64 = 10.0;

/// A sliding window of capture timestamps that enforces C14 §6's limits.
#[derive(Debug, Default)]
pub struct RateLimiter {
    sent: VecDeque<u64>,
}

impl RateLimiter {
    /// Record a capture at `now_ms` if the limits allow it.
    ///
    /// `gap_ms` is the minimum distance from the previous capture; at most
    /// `max_per_hour` captures are allowed in any 60-minute window.
    pub fn try_acquire(&mut self, now_ms: u64, gap_ms: u64, max_per_hour: usize) -> bool {
        while let Some(oldest) = self.sent.front() {
            if now_ms.saturating_sub(*oldest) < HOUR_MS {
                break;
            }
            self.sent.pop_front();
        }
        if let Some(last) = self.sent.back()
            && now_ms.saturating_sub(*last) < gap_ms
        {
            return false;
        }
        if self.sent.len() >= max_per_hour {
            return false;
        }
        self.sent.push_back(now_ms);
        true
    }

    /// How many captures the window currently holds (for tests/diagnostics).
    pub fn len(&self) -> usize {
        self.sent.len()
    }

    /// True when nothing was captured yet.
    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }
}

/// The on-device screen change detector (C14 §6).
#[derive(Debug, Default)]
pub struct ScreenWatch {
    /// The thumbnail of the last frame that was actually sent.
    last_sent: Option<Vec<u8>>,
    limiter: RateLimiter,
}

impl ScreenWatch {
    /// Observe one thumbnail and say whether a coaching screenshot is due.
    ///
    /// `coding` is true when a project is connected or the code tab is active;
    /// outside coding nothing is captured. The stored reference frame only
    /// moves on a real send, so a change that could not be sent (rate limit,
    /// not coding yet) is still detected once the budget allows.
    pub fn observe(&mut self, thumbnail: &[u8], now_ms: u64, coding: bool) -> bool {
        let changed = match &self.last_sent {
            None => true,
            Some(last) => mean_absolute_difference(last, thumbnail) >= SCREEN_CHANGE_THRESHOLD,
        };
        if !coding || !changed {
            return false;
        }
        if !self
            .limiter
            .try_acquire(now_ms, SCREEN_MIN_GAP_MS, SCREEN_MAX_PER_HOUR)
        {
            return false;
        }
        self.last_sent = Some(thumbnail.to_vec());
        true
    }

    /// Forget the reference frame (a new meeting starts from a clean slate).
    pub fn reset(&mut self) {
        self.last_sent = None;
        self.limiter = RateLimiter::default();
    }
}

/// One prompt per folder per meeting (C14 §1).
#[derive(Debug, Default)]
pub struct PromptBook {
    meeting: String,
    seen: BTreeSet<String>,
}

impl PromptBook {
    /// Ask whether `path` should be offered in `meeting`.
    ///
    /// The first call for a folder records it, so both Connect and Not now
    /// suppress a second prompt in the same meeting. A new meeting starts with
    /// an empty book.
    pub fn should_prompt(&mut self, meeting: &str, path: &str) -> bool {
        if self.meeting != meeting {
            self.meeting = meeting.to_owned();
            self.seen.clear();
        }
        if path.is_empty() {
            return false;
        }
        self.seen.insert(path.to_owned())
    }

    /// Forget every prompt (a new meeting was started).
    pub fn clear(&mut self) {
        self.meeting.clear();
        self.seen.clear();
    }
}

/// Debounce for `workspace.git` (C14 §3).
#[derive(Debug, Default)]
pub struct DiffDebounce {
    last_sent: Option<String>,
    candidate: Option<String>,
    since: Option<u64>,
}

impl DiffDebounce {
    /// Feed the current working-tree signature and get the one to send, if any.
    ///
    /// A signature is returned once it differs from the last sent one and has
    /// not changed for `debounce_ms`; an unchanged tree returns nothing.
    pub fn observe(
        &mut self,
        signature: Option<&str>,
        now_ms: u64,
        debounce_ms: u64,
    ) -> Option<String> {
        let Some(signature) = signature else {
            self.candidate = None;
            self.since = None;
            return None;
        };
        if self.last_sent.as_deref() == Some(signature) {
            self.candidate = None;
            self.since = None;
            return None;
        }
        if self.candidate.as_deref() != Some(signature) {
            self.candidate = Some(signature.to_owned());
            self.since = Some(now_ms);
            return None;
        }
        let since = self.since?;
        if now_ms.saturating_sub(since) < debounce_ms {
            return None;
        }
        self.last_sent = Some(signature.to_owned());
        self.candidate = None;
        self.since = None;
        Some(signature.to_owned())
    }

    /// Mark a signature as sent (the first sync on connect).
    pub fn mark_sent(&mut self, signature: String) {
        self.last_sent = Some(signature);
        self.candidate = None;
        self.since = None;
    }

    /// True when nothing was sent for this folder yet.
    pub fn is_empty(&self) -> bool {
        self.last_sent.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_limiter_enforces_the_gap_and_the_hourly_cap() {
        let mut limiter = RateLimiter::default();
        assert!(limiter.try_acquire(0, SCREEN_MIN_GAP_MS, 3));
        assert!(
            !limiter.try_acquire(1_000, SCREEN_MIN_GAP_MS, 3),
            "too soon"
        );
        assert!(limiter.try_acquire(8_000, SCREEN_MIN_GAP_MS, 3));
        assert!(limiter.try_acquire(16_000, SCREEN_MIN_GAP_MS, 3));
        assert_eq!(limiter.len(), 3);
        // The per-hour cap refuses the next one even after the gap.
        assert!(!limiter.try_acquire(24_000, SCREEN_MIN_GAP_MS, 3));
        // ... and the window frees up once the oldest is an hour old.
        assert!(limiter.try_acquire(60 * 60 * 1_000, SCREEN_MIN_GAP_MS, 3));
        assert_eq!(limiter.len(), 3);
    }

    #[test]
    fn the_rate_limiter_never_goes_negative_on_a_clock_skew() {
        let mut limiter = RateLimiter::default();
        assert!(limiter.try_acquire(10_000, SCREEN_MIN_GAP_MS, 120));
        // A clock that moved backwards still cannot bypass the gap.
        assert!(!limiter.try_acquire(5_000, SCREEN_MIN_GAP_MS, 120));
        assert!(limiter.try_acquire(20_000, SCREEN_MIN_GAP_MS, 120));
    }

    #[test]
    fn screen_changes_below_the_threshold_are_ignored() {
        let mut watch = ScreenWatch::default();
        let base = vec![100u8; 64 * 40];
        assert!(watch.observe(&base, 0, true), "the first frame is a change");

        // A tiny change (under the threshold) is not worth a screenshot.
        let mut tiny = base.clone();
        tiny[0] = 104;
        assert!(!watch.observe(&tiny, 1_000, true));

        // A large, sustained change is.
        let bright = vec![200u8; 64 * 40];
        assert!(watch.observe(&bright, 9_000, true));
    }

    #[test]
    fn nothing_is_captured_outside_coding() {
        let mut watch = ScreenWatch::default();
        let base = vec![50u8; 64 * 40];
        assert!(!watch.observe(&base, 0, false));
        // The reference frame did not move, so the first coding tick sends.
        assert!(watch.observe(&base, 1_000, true));
        assert!(
            !watch.observe(&base, 2_000, true),
            "unchanged since the send"
        );
    }

    #[test]
    fn the_change_score_uses_the_mean_absolute_difference() {
        // A flat half-bright frame against a black one scores 128.
        let black = vec![0u8; 100];
        let grey = vec![128u8; 100];
        assert!((mean_absolute_difference(&black, &grey) - 128.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_folder_is_prompted_once_per_meeting() {
        let mut book = PromptBook::default();
        assert!(book.should_prompt("m1", "/code/api"));
        assert!(!book.should_prompt("m1", "/code/api"));
        assert!(book.should_prompt("m1", "/code/web"));
        // A new meeting offers the same folders again.
        assert!(book.should_prompt("m2", "/code/api"));
        // Blank paths never prompt.
        assert!(!book.should_prompt("m2", ""));
    }

    #[test]
    fn the_git_diff_is_debounced_until_the_tree_settles() {
        let mut watch = DiffDebounce::default();
        // No repository: nothing.
        assert_eq!(watch.observe(None, 0, DIFF_DEBOUNCE_MS), None);

        // First sighting: start the timer.
        assert_eq!(watch.observe(Some("a"), 1_000, DIFF_DEBOUNCE_MS), None);
        // Changed again within the window: restart.
        assert_eq!(watch.observe(Some("b"), 2_000, DIFF_DEBOUNCE_MS), None);
        // Still settling at 3 s (1 s after "b").
        assert_eq!(watch.observe(Some("b"), 3_000, DIFF_DEBOUNCE_MS), None);
        // Settled for 2 s: send.
        assert_eq!(
            watch.observe(Some("b"), 4_000, DIFF_DEBOUNCE_MS),
            Some("b".to_owned())
        );
        // Nothing new after the send.
        assert_eq!(watch.observe(Some("b"), 5_000, DIFF_DEBOUNCE_MS), None);
        // A new change starts a new timer.
        assert_eq!(watch.observe(Some("c"), 6_000, DIFF_DEBOUNCE_MS), None);
        assert_eq!(
            watch.observe(Some("c"), 8_000, DIFF_DEBOUNCE_MS),
            Some("c".to_owned())
        );
    }

    #[test]
    fn a_marked_signature_is_not_sent_again() {
        let mut watch = DiffDebounce::default();
        watch.mark_sent("a".to_owned());
        assert_eq!(watch.observe(Some("a"), 0, DIFF_DEBOUNCE_MS), None);
        assert!(!watch.is_empty());
    }
}
