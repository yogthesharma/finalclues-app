//! Login state: device flow, access token caching and refresh rotation.
//!
//! The access token lives in memory only (C1). The refresh token is stored
//! through a [`TokenStore`]; every refresh returns a new refresh token and the
//! old one is replaced immediately.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::api::{
    AcceptNoticeResponse, ApiClient, ApiError, BillingRates, CloudFolder, CloudMeeting,
    DeviceCodeRequest, DeviceCodeResponse, DeviceTokenResponse, MeResponse,
};
use crate::device_flow::{self, CancelToken, DeviceFlowProgress};
use crate::token_store::{TokenStore, TokenStoreError};

/// Refresh the access token when less than this much lifetime remains (C1).
pub const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);

/// Polling behaviour for the device flow. Production uses the server-provided
/// interval and a 5 second `slow_down` increment; tests inject short values.
#[derive(Debug, Clone, Copy)]
pub struct PollTiming {
    /// Override the initial interval returned by fox-api.
    pub initial_interval: Option<Duration>,
    /// Amount added to the interval on `slow_down` (C2 requires 5 seconds).
    pub slow_down_increment: Duration,
}

impl Default for PollTiming {
    fn default() -> Self {
        Self {
            initial_interval: None,
            slow_down_increment: Duration::from_secs(5),
        }
    }
}

/// The stored login state, as read from the token store.
///
/// [`AuthManager::login_state`] distinguishes "no token" from "could not read
/// the store": an unreadable file must not be mistaken for a sign-out, because
/// that would flash the sign-in screen while the account is still valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginState {
    /// A refresh token is stored.
    SignedIn,
    /// The store is readable and empty.
    SignedOut,
    /// The store could not be read; the caller should keep its previous state.
    Unknown,
}

/// Errors from authentication.
#[derive(Debug, Error)]
pub enum AuthError {
    /// There is no stored refresh token.
    #[error("not logged in; please run `finalclues login`")]
    NotLoggedIn,
    /// fox-api rejected the refresh token; it has been deleted.
    #[error("your session has expired; please run `finalclues login`")]
    SessionExpired,
    /// The user clicked Deny on the device page.
    #[error("login was denied")]
    LoginDenied,
    /// The device code expired before the user approved it.
    #[error("the login code expired; run `finalclues login` again")]
    CodeExpired,
    /// The user cancelled the pending login.
    #[error("login cancelled")]
    Cancelled,
    /// The token store failed.
    #[error("token storage failed: {0}")]
    TokenStore(#[from] TokenStoreError),
    /// The HTTP request failed.
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[derive(Debug, Clone)]
struct CachedAccess {
    token: String,
    expires_at: Instant,
}

/// Holds the in-memory access token and coordinates login and refresh.
pub struct AuthManager {
    api: ApiClient,
    store: Arc<dyn TokenStore>,
    access: RwLock<Option<CachedAccess>>,
    /// Serialises refreshes. fox-api rotates the refresh token on every use and
    /// treats a second use of the old one as theft (it revokes the device), so
    /// two concurrent refreshes would sign the user out.
    refresh_lock: tokio::sync::Mutex<()>,
}

impl AuthManager {
    /// Create an auth manager. The token store is shared with the caller so a
    /// GUI can observe the same stored refresh token.
    pub fn new(api: ApiClient, store: Arc<dyn TokenStore>) -> Self {
        Self {
            api,
            store,
            access: RwLock::new(None),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// The underlying HTTP client.
    pub fn api(&self) -> &ApiClient {
        &self.api
    }

    /// True when a refresh token is stored. Reads through the (cached) token
    /// store, so repeated calls do not hit disk or the keychain again.
    ///
    /// A read error is reported as `false`; callers that drive the sign-in UI
    /// should use [`Self::login_state`] instead so an unreadable store does not
    /// count as a sign-out.
    pub fn is_logged_in(&self) -> bool {
        matches!(self.login_state(), LoginState::SignedIn)
    }

    /// The stored login state, keeping "unreadable" separate from "empty".
    ///
    /// Read errors are logged (never the token) and returned as
    /// [`LoginState::Unknown`], which callers treat as "keep the current state".
    pub fn login_state(&self) -> LoginState {
        match self.store.get_refresh_token() {
            Ok(Some(_)) => LoginState::SignedIn,
            Ok(None) => LoginState::SignedOut,
            Err(err) => {
                tracing::warn!(error = %err, "could not read the stored login state");
                LoginState::Unknown
            }
        }
    }

    /// Cache an access token returned by login or notice acceptance.
    pub fn set_access_token(&self, token: impl Into<String>, expires_in: u64) {
        let cached = CachedAccess {
            token: token.into(),
            expires_at: Instant::now() + Duration::from_secs(expires_in),
        };
        *self
            .access
            .write()
            .expect("auth access token lock is not poisoned") = Some(cached);
    }

    /// The cached access token, if it still has more than [`REFRESH_MARGIN`]
    /// left.
    pub fn cached_access_token(&self) -> Option<String> {
        let cached = self
            .access
            .read()
            .expect("auth access token lock is not poisoned")
            .clone()?;
        let remaining = cached.expires_at.saturating_duration_since(Instant::now());
        (remaining > REFRESH_MARGIN).then_some(cached.token)
    }

    fn clear_access_token(&self) {
        *self
            .access
            .write()
            .expect("auth access token lock is not poisoned") = None;
    }

    fn expire_session(&self) -> AuthError {
        if let Err(err) = self.store.delete_refresh_token() {
            tracing::warn!(error = %err, "could not delete the rejected refresh token");
        }
        self.clear_access_token();
        AuthError::SessionExpired
    }

    /// Drop the cached access token so the next connection fetches a fresh
    /// one. Used when the server says the privacy notice is outdated: once it
    /// is accepted on the website, only a newly issued token carries the new
    /// version, so a still-valid cached token must not be reused.
    pub fn forget_access_token(&self) {
        self.clear_access_token();
    }

    /// Return a valid access token, refreshing when needed.
    pub async fn access_token(&self) -> Result<String, AuthError> {
        if let Some(token) = self.cached_access_token() {
            return Ok(token);
        }
        let _guard = self.refresh_lock.lock().await;
        // Another caller may have refreshed while we waited for the lock.
        if let Some(token) = self.cached_access_token() {
            return Ok(token);
        }
        self.refresh_locked().await
    }

    /// Refresh after fox-api rejected `rejected` with `401`. When another
    /// caller already refreshed meanwhile, its token is returned instead of
    /// spending the refresh token a second time.
    async fn refresh_after_rejected(&self, rejected: &str) -> Result<String, AuthError> {
        let _guard = self.refresh_lock.lock().await;
        if let Some(token) = self.cached_access_token()
            && token != rejected
        {
            return Ok(token);
        }
        self.refresh_locked().await
    }

    /// Refresh unconditionally from the stored refresh token. Stores the
    /// rotated refresh token before returning the new access token.
    pub async fn refresh_access_token(&self) -> Result<String, AuthError> {
        let _guard = self.refresh_lock.lock().await;
        self.refresh_locked().await
    }

    /// The refresh itself; callers must hold `refresh_lock`.
    async fn refresh_locked(&self) -> Result<String, AuthError> {
        let refresh_token = self
            .store
            .get_refresh_token()?
            .ok_or(AuthError::NotLoggedIn)?;

        match self.api.refresh(&refresh_token).await {
            Ok(response) => {
                self.store.set_refresh_token(&response.refresh_token)?;
                let token = response.access_token;
                self.set_access_token(&token, response.expires_in);
                Ok(token)
            }
            Err(err) if err.is_unauthorized() => Err(self.expire_session()),
            Err(err) => Err(err.into()),
        }
    }

    /// `POST /api/device/code`; show the code to the user, then poll with
    /// [`Self::wait_for_device_login`].
    pub async fn start_device_login(
        &self,
        request: &DeviceCodeRequest,
    ) -> Result<DeviceCodeResponse, AuthError> {
        Ok(self.api.start_device_code(request).await?)
    }

    /// Poll until the user approves, denies, or the code expires. On success
    /// the refresh token is stored and the access token cached.
    pub async fn wait_for_device_login(
        &self,
        code: &DeviceCodeResponse,
        timing: PollTiming,
    ) -> Result<DeviceTokenResponse, AuthError> {
        self.wait_for_device_login_cancellable(code, timing, &CancelToken::new(), |_| {})
            .await
    }

    /// Like [`Self::wait_for_device_login`], but stoppable through `cancel` and
    /// reporting `authorization_pending` / `slow_down` progress to the caller
    /// (the settings window uses this to drive its Cancel button and status).
    pub async fn wait_for_device_login_cancellable(
        &self,
        code: &DeviceCodeResponse,
        timing: PollTiming,
        cancel: &CancelToken,
        progress: impl FnMut(DeviceFlowProgress) + Send,
    ) -> Result<DeviceTokenResponse, AuthError> {
        let response = device_flow::run(&self.api, code, timing, cancel, progress).await?;
        self.store.set_refresh_token(&response.refresh_token)?;
        self.set_access_token(&response.access_token, response.expires_in);
        Ok(response)
    }

    /// Run an authenticated fox-api call, refreshing the access token once and
    /// retrying when fox-api answers `401` (C1).
    ///
    /// A `401` from the retry is returned as-is: the refresh token is still
    /// valid (otherwise [`Self::refresh_access_token`] would have failed and
    /// expired the session), so it must not be deleted here.
    async fn call_with_refresh<T, F, Fut>(&self, call: F) -> Result<T, AuthError>
    where
        F: Fn(String) -> Fut,
        Fut: std::future::Future<Output = Result<T, ApiError>>,
    {
        let token = self.access_token().await?;
        match call(token.clone()).await {
            Ok(value) => Ok(value),
            Err(err) if err.is_unauthorized() => {
                let token = self.refresh_after_rejected(&token).await?;
                Ok(call(token).await?)
            }
            Err(err) => Err(err.into()),
        }
    }

    /// `GET /api/me`.
    pub async fn me(&self) -> Result<MeResponse, AuthError> {
        self.call_with_refresh(|token| async move { self.api.me(&token).await })
            .await
    }

    /// `GET /api/billing/rates` (C7 v3), with token refresh.
    pub async fn billing_rates(&self) -> Result<BillingRates, AuthError> {
        self.call_with_refresh(|token| async move { self.api.billing_rates(&token).await })
            .await
    }

    /// `GET /api/meetings/folders` (C9), with token refresh. Every page is
    /// fetched, so the pull never mistakes a folder past page one for deleted.
    pub async fn cloud_folders(&self) -> Result<Vec<CloudFolder>, AuthError> {
        self.call_with_refresh(|token| async move { self.api.all_folders(&token).await })
            .await
    }

    /// `POST /api/meetings/folders` (C9), with token refresh.
    pub async fn create_cloud_folder(&self, name: &str) -> Result<CloudFolder, AuthError> {
        self.call_with_refresh(|token| async move { self.api.create_folder(&token, name).await })
            .await
    }

    /// `PATCH /api/meetings/folders/{id}` (C9), with token refresh. The
    /// optional `memory_mode` is `"on"` or `"off"`.
    pub async fn rename_cloud_folder(
        &self,
        id: &str,
        name: &str,
        memory_mode: Option<&str>,
    ) -> Result<CloudFolder, AuthError> {
        self.call_with_refresh(|token| async move {
            self.api.rename_folder(&token, id, name, memory_mode).await
        })
        .await
    }

    /// `DELETE /api/meetings/folders/{id}` (C9), with token refresh.
    pub async fn delete_cloud_folder(&self, id: &str) -> Result<(), AuthError> {
        self.call_with_refresh(|token| async move { self.api.delete_folder(&token, id).await })
            .await
    }

    /// `POST /api/meetings/folders/{id}/save-as-folder` (C9).
    pub async fn save_cloud_folder_as_folder(
        &self,
        id: &str,
        name: &str,
    ) -> Result<CloudFolder, AuthError> {
        self.call_with_refresh(|token| async move {
            self.api.save_folder_as_folder(&token, id, name).await
        })
        .await
    }

    /// `GET /api/meetings/{id}` (C9), with token refresh.
    pub async fn cloud_meeting(&self, id: &str) -> Result<CloudMeeting, AuthError> {
        self.call_with_refresh(|token| async move { self.api.meeting(&token, id).await })
            .await
    }

    /// `GET /api/meetings` (C9), every page, with token refresh.
    pub async fn cloud_meetings(&self) -> Result<Vec<CloudMeeting>, AuthError> {
        self.call_with_refresh(|token| async move { self.api.all_meetings(&token).await })
            .await
    }

    /// `POST /api/meetings/{id}/move` (C9), with token refresh.
    pub async fn move_cloud_meeting(
        &self,
        id: &str,
        folder_id: &str,
    ) -> Result<CloudMeeting, AuthError> {
        self.call_with_refresh(
            |token| async move { self.api.move_meeting(&token, id, folder_id).await },
        )
        .await
    }

    /// `DELETE /api/meetings/{id}` (C9), with token refresh.
    pub async fn delete_cloud_meeting(&self, id: &str) -> Result<(), AuthError> {
        self.call_with_refresh(|token| async move { self.api.delete_meeting(&token, id).await })
            .await
    }

    /// `PATCH /api/meetings/{id}` (C9), with token refresh.
    pub async fn rename_cloud_meeting(
        &self,
        id: &str,
        title: &str,
    ) -> Result<CloudMeeting, AuthError> {
        self.call_with_refresh(
            |token| async move { self.api.rename_meeting(&token, id, title).await },
        )
        .await
    }

    /// `POST /api/notice/accept`; caches the new access token.
    pub async fn accept_notice(&self, version: i64) -> Result<AcceptNoticeResponse, AuthError> {
        let response = self
            .call_with_refresh(|token| async move { self.api.accept_notice(&token, version).await })
            .await?;
        self.set_access_token(&response.access_token, response.expires_in);
        Ok(response)
    }

    /// Revoke this device (best effort) and delete the stored refresh token.
    /// Network and revocation errors are logged but do not prevent the local
    /// logout.
    pub async fn logout(&self, device_id: Option<&str>) -> Result<(), AuthError> {
        if let Some(device_id) = device_id.filter(|id| !id.is_empty())
            && let Err(err) = self
                .call_with_refresh(|token| async move {
                    self.api.revoke_device(&token, device_id).await
                })
                .await
        {
            tracing::warn!(error = %err, "could not revoke the device; logging out locally");
        }

        self.clear_tokens()
    }

    /// Delete the stored refresh token and forget the cached access token
    /// without calling fox-api. Used when fox-realtime reports that the device
    /// was revoked (C3 `4401` "This device was signed out.", C8 §4) and after a
    /// logout has already revoked the device.
    pub fn clear_tokens(&self) -> Result<(), AuthError> {
        self.store.delete_refresh_token()?;
        self.clear_access_token();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::api::ApiClient;
    use crate::token_store::{MemoryTokenStore, TokenStoreError};

    /// A store whose reads always fail, to model an unreadable credentials file.
    struct FailingStore;

    impl TokenStore for FailingStore {
        fn get_refresh_token(&self) -> Result<Option<String>, TokenStoreError> {
            Err(TokenStoreError::Io(std::io::Error::other("boom")))
        }

        fn set_refresh_token(&self, _token: &str) -> Result<(), TokenStoreError> {
            Ok(())
        }

        fn delete_refresh_token(&self) -> Result<(), TokenStoreError> {
            Ok(())
        }
    }

    fn manager(store: Arc<dyn TokenStore>) -> AuthManager {
        AuthManager::new(ApiClient::new("http://127.0.0.1:1"), store)
    }

    #[test]
    fn login_state_separates_empty_unreadable_and_stored() {
        let empty = manager(Arc::new(MemoryTokenStore::new()));
        assert_eq!(empty.login_state(), LoginState::SignedOut);
        assert!(!empty.is_logged_in());

        let stored = manager(Arc::new(MemoryTokenStore::with_token("frt_abc")));
        assert_eq!(stored.login_state(), LoginState::SignedIn);
        assert!(stored.is_logged_in());

        // A read error is "unknown", never "signed out": the sign-in UI keeps
        // its previous state instead of flashing the sign-in screen.
        let broken = manager(Arc::new(FailingStore));
        assert_eq!(broken.login_state(), LoginState::Unknown);
        assert!(!broken.is_logged_in());
    }

    #[test]
    fn a_freshly_stored_token_reads_back_as_signed_in() {
        // What `refresh_account` sees right after a device login stored the
        // rotated token: it must not flip back to signed out.
        let store = Arc::new(MemoryTokenStore::new());
        let auth = manager(store.clone());
        store.set_refresh_token("frt_new").expect("store the token");
        assert_eq!(auth.login_state(), LoginState::SignedIn);
        assert!(auth.is_logged_in());
    }
}
