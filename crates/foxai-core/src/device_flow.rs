//! The C2 device-flow polling driver.
//!
//! [`run`] waits, polls `POST /api/device/token`, and decides what happens
//! next: `authorization_pending` keeps polling, `slow_down` grows the interval
//! by five seconds (C2), approval returns the tokens, denial and expiry stop.
//!
//! The HTTP calls are abstracted behind [`DeviceFlowApi`] so the driver is
//! tested against a fake instead of a network server. [`CancelToken`] lets a
//! window stop a poll that is already in flight (the settings Cancel button)
//! without waiting for the next interval or the code to expire.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::api::{
    ApiClient, ApiError, DeviceCodeRequest, DeviceCodeResponse, DevicePollOutcome,
    DeviceTokenResponse,
};
use crate::auth::{AuthError, PollTiming};

/// The device-flow HTTP operations. Implemented by [`ApiClient`]; tests use a
/// fake with scripted outcomes.
pub trait DeviceFlowApi {
    /// `POST /api/device/code` (C2).
    fn start_device_code(
        &self,
        request: &DeviceCodeRequest,
    ) -> impl Future<Output = Result<DeviceCodeResponse, ApiError>> + Send;

    /// One poll of `POST /api/device/token` (C2).
    fn poll_device_token(
        &self,
        device_code: &str,
    ) -> impl Future<Output = Result<DevicePollOutcome, ApiError>> + Send;
}

impl DeviceFlowApi for ApiClient {
    async fn start_device_code(
        &self,
        request: &DeviceCodeRequest,
    ) -> Result<DeviceCodeResponse, ApiError> {
        ApiClient::start_device_code(self, request).await
    }

    async fn poll_device_token(&self, device_code: &str) -> Result<DevicePollOutcome, ApiError> {
        ApiClient::poll_device_token(self, device_code).await
    }
}

/// A one-way cancellation flag a running device login checks while it waits.
#[derive(Debug)]
pub struct CancelToken {
    sender: watch::Sender<bool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self {
            sender: watch::channel(false).0,
        }
    }
}

impl CancelToken {
    /// Create a token that is not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel the login. A login that already finished is unaffected.
    pub fn cancel(&self) {
        // `send_replace` also stores the value when no receiver is subscribed
        // yet (a cancel between polls, or before the first one).
        let _ = self.sender.send_replace(true);
    }

    /// True once [`Self::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        *self.sender.borrow()
    }

    /// Resolve immediately when already cancelled, otherwise when [`Self::cancel`]
    /// is called.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut receiver = self.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        // The sender lives in `self`, so `changed` only fails at shutdown.
        let _ = receiver.changed().await;
    }
}

/// What the driver does after one poll.
#[derive(Debug)]
pub enum DeviceFlowStep {
    /// The user has not decided yet; poll again after the interval.
    Pending,
    /// fox-api asked the client to slow down; the interval grew.
    SlowDown,
    /// The login was approved and the tokens were issued.
    Approved(DeviceTokenResponse),
    /// The user denied the login.
    Denied,
    /// The device code expired before it was approved.
    Expired,
}

/// Progress reported to a UI while the driver polls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFlowProgress {
    /// A poll returned `authorization_pending`.
    Pending,
    /// A poll returned `slow_down`; the interval was increased.
    SlowDown,
}

/// The polling schedule and terminal-state decisions of the C2 device flow.
pub struct DeviceFlowDriver {
    interval: Duration,
    slow_down_increment: Duration,
    deadline: Instant,
}

impl DeviceFlowDriver {
    /// Build a driver for `code`. Production uses the server's interval and a
    /// five second `slow_down` increment (C2); tests inject short values.
    pub fn new(code: &DeviceCodeResponse, timing: PollTiming) -> Self {
        let interval = timing
            .initial_interval
            .unwrap_or_else(|| Duration::from_secs(code.interval.max(1)));
        let now = Instant::now();
        let deadline = now
            .checked_add(Duration::from_secs(code.expires_in))
            .unwrap_or(now);
        Self {
            interval,
            slow_down_increment: timing.slow_down_increment,
            deadline,
        }
    }

    /// The current delay between polls.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// How long to wait before the next poll, or `None` when the code expired.
    pub fn next_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        if now >= self.deadline {
            return None;
        }
        Some(
            self.interval
                .min(self.deadline.saturating_duration_since(now)),
        )
    }

    /// True once the device code expired.
    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// Apply one poll outcome and decide what the driver does next.
    pub fn on_outcome(&mut self, outcome: DevicePollOutcome) -> DeviceFlowStep {
        match outcome {
            DevicePollOutcome::Success(response) => DeviceFlowStep::Approved(response),
            DevicePollOutcome::Pending => DeviceFlowStep::Pending,
            DevicePollOutcome::SlowDown => {
                self.interval = self.interval.saturating_add(self.slow_down_increment);
                DeviceFlowStep::SlowDown
            }
            DevicePollOutcome::AccessDenied => DeviceFlowStep::Denied,
            DevicePollOutcome::ExpiredToken => DeviceFlowStep::Expired,
        }
    }
}

/// Poll `api` until the login is approved, denied, expires, or `cancel` fires.
///
/// On success the caller stores the tokens; [`AuthError`] carries the terminal
/// state otherwise ([`AuthError::Cancelled`] for the Cancel button).
pub async fn run<A, F>(
    api: &A,
    code: &DeviceCodeResponse,
    timing: PollTiming,
    cancel: &CancelToken,
    mut on_progress: F,
) -> Result<DeviceTokenResponse, AuthError>
where
    A: DeviceFlowApi + Sync,
    F: FnMut(DeviceFlowProgress) + Send,
{
    let mut driver = DeviceFlowDriver::new(code, timing);
    loop {
        let Some(wait) = driver.next_wait() else {
            return Err(AuthError::CodeExpired);
        };
        tokio::select! {
            _ = cancel.cancelled() => return Err(AuthError::Cancelled),
            _ = tokio::time::sleep(wait) => {}
        }
        if driver.expired() {
            return Err(AuthError::CodeExpired);
        }

        let outcome = api.poll_device_token(&code.device_code).await?;
        match driver.on_outcome(outcome) {
            DeviceFlowStep::Pending => on_progress(DeviceFlowProgress::Pending),
            DeviceFlowStep::SlowDown => on_progress(DeviceFlowProgress::SlowDown),
            DeviceFlowStep::Approved(response) => return Ok(response),
            DeviceFlowStep::Denied => return Err(AuthError::LoginDenied),
            DeviceFlowStep::Expired => return Err(AuthError::CodeExpired),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn code(expires_in: u64, interval: u64) -> DeviceCodeResponse {
        serde_json::from_value(json!({
            "device_code": "fdc_test",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://fox.example/device",
            "verification_uri_complete": "https://fox.example/device?code=WDJB-MJHT",
            "expires_in": expires_in,
            "interval": interval
        }))
        .expect("device code")
    }

    fn token_response() -> DeviceTokenResponse {
        serde_json::from_value(json!({
            "access_token": "access_new",
            "expires_in": 3600,
            "refresh_token": "frt_new",
            "device_id": "device_1",
            "user": {"id": "user_1", "email": "user@example.com", "plan": "credits"}
        }))
        .expect("token response")
    }

    #[test]
    fn driver_uses_the_server_interval_and_grows_it_on_slow_down() {
        let mut driver = DeviceFlowDriver::new(&code(600, 5), PollTiming::default());
        assert_eq!(driver.interval(), Duration::from_secs(5));
        assert!(driver.next_wait().is_some());

        assert!(matches!(
            driver.on_outcome(DevicePollOutcome::Pending),
            DeviceFlowStep::Pending
        ));
        assert_eq!(
            driver.interval(),
            Duration::from_secs(5),
            "pending keeps it"
        );

        assert!(matches!(
            driver.on_outcome(DevicePollOutcome::SlowDown),
            DeviceFlowStep::SlowDown
        ));
        assert_eq!(
            driver.interval(),
            Duration::from_secs(10),
            "slow_down adds five seconds (C2)"
        );
    }

    #[test]
    fn driver_reports_expiry_before_the_first_poll() {
        let driver = DeviceFlowDriver::new(&code(0, 5), PollTiming::default());
        assert!(driver.expired());
        assert_eq!(driver.next_wait(), None);
    }

    #[test]
    fn driver_maps_terminal_poll_outcomes() {
        let mut driver = DeviceFlowDriver::new(&code(600, 5), PollTiming::default());
        assert!(matches!(
            driver.on_outcome(DevicePollOutcome::Success(token_response())),
            DeviceFlowStep::Approved(response) if response.access_token == "access_new"
        ));
        assert!(matches!(
            driver.on_outcome(DevicePollOutcome::AccessDenied),
            DeviceFlowStep::Denied
        ));
        assert!(matches!(
            driver.on_outcome(DevicePollOutcome::ExpiredToken),
            DeviceFlowStep::Expired
        ));
    }
}
