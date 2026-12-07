//! Typed HTTP client for fox-api.
//!
//! Only the endpoints needed by the CLI are implemented, matching contracts
//! C1, C2 and C5. All bodies are JSON with `snake_case` keys. Errors are
//! `{"error": "<code>", "message": "<text>"}`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::platform;

/// Errors from a fox-api request.
#[derive(Debug, Error)]
pub enum ApiError {
    /// The request could not be sent or the response could not be read.
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    /// fox-api returned a non-success status.
    #[error("fox-api returned {status} ({code}): {message}")]
    Status {
        /// HTTP status code.
        status: u16,
        /// Machine-readable error code.
        code: String,
        /// Human-readable message.
        message: String,
    },
    /// A response body did not match the contract.
    #[error("unexpected response from fox-api: {0}")]
    Decode(String),
}

impl ApiError {
    /// True for any `401`, which C1 says means the stored refresh token must
    /// be deleted and the user must run `finalclues login` again.
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Status { status: 401, .. })
    }
}

fn decode_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|err| ApiError::Decode(err.to_string()))
}

fn error_from(status: u16, body: &[u8]) -> ApiError {
    let parsed: Option<ErrorBody> = serde_json::from_slice(body).ok();
    match parsed {
        Some(error) => ApiError::Status {
            status,
            code: error.error,
            message: error.message,
        },
        None => ApiError::Status {
            status,
            code: "http_error".to_owned(),
            message: String::from_utf8_lossy(body).trim().to_owned(),
        },
    }
}

/// The error object used by fox-api.
#[derive(Debug, Clone, Deserialize)]
pub struct ErrorBody {
    /// Machine-readable code, for example `authorization_pending`.
    #[serde(default)]
    pub error: String,
    /// Human-readable text.
    #[serde(default)]
    pub message: String,
}

/// Request body for `POST /api/device/code` (C2).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceCodeRequest {
    /// `fox-app/<version>`.
    pub client: String,
    /// Human-readable device name.
    pub device_name: String,
    /// `macos-arm64`, `windows-x64`, …
    pub platform: String,
}

/// Response from `POST /api/device/code` (C2).
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCodeResponse {
    /// Opaque code polled by the client.
    pub device_code: String,
    /// Code shown to the user, `XXXX-XXXX`.
    pub user_code: String,
    /// Base verification URL.
    pub verification_uri: String,
    /// Verification URL with the code filled in.
    pub verification_uri_complete: String,
    /// Seconds until the device code expires.
    pub expires_in: u64,
    /// Initial polling interval in seconds.
    pub interval: u64,
}

#[derive(Debug, Serialize)]
struct DeviceTokenRequest<'a> {
    device_code: &'a str,
}

/// The user account summary included in login responses.
#[derive(Debug, Clone, Deserialize)]
pub struct UserSummary {
    /// User id.
    #[serde(default)]
    pub id: String,
    /// Email address.
    #[serde(default)]
    pub email: String,
    /// `credits` or `none` (C1/C7).
    #[serde(default)]
    pub plan: String,
}

/// Response from a successful device token exchange (C2).
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceTokenResponse {
    /// Bearer access token.
    pub access_token: String,
    /// Access token lifetime in seconds.
    pub expires_in: u64,
    /// Refresh token, to be stored in the keychain.
    pub refresh_token: String,
    /// Device id created by fox-api.
    pub device_id: String,
    /// Signed-in user.
    pub user: UserSummary,
}

/// Result of one poll of `POST /api/device/token`.
#[derive(Debug, Clone)]
pub enum DevicePollOutcome {
    /// The user approved the login.
    Success(DeviceTokenResponse),
    /// `authorization_pending`; keep polling at the same interval.
    Pending,
    /// `slow_down`; add 5 seconds to the interval.
    SlowDown,
    /// `access_denied`; stop.
    AccessDenied,
    /// `expired_token`; stop.
    ExpiredToken,
}

/// `POST /api/token/refresh` request (C1).
#[derive(Debug, Serialize)]
struct RefreshRequest<'a> {
    refresh_token: &'a str,
}

/// `POST /api/token/refresh` response (C1).
#[derive(Debug, Clone, Deserialize)]
pub struct RefreshResponse {
    /// New bearer access token.
    pub access_token: String,
    /// Lifetime in seconds.
    pub expires_in: u64,
    /// New refresh token; the old one is now invalid.
    pub refresh_token: String,
}

/// One device in `GET /api/me`.
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInfo {
    /// Device id.
    #[serde(default)]
    pub id: String,
    /// Device name.
    #[serde(default)]
    pub name: String,
    /// Platform string.
    #[serde(default)]
    pub platform: String,
    /// Client version reported at login.
    #[serde(default)]
    pub client_version: String,
    /// RFC 3339 creation time.
    #[serde(default)]
    pub created_at: Option<String>,
    /// RFC 3339 last-seen time.
    #[serde(default)]
    pub last_seen_at: Option<String>,
}

/// `GET /api/me` response (C2).
#[derive(Debug, Clone, Deserialize)]
pub struct MeResponse {
    /// User id.
    #[serde(default)]
    pub id: String,
    /// Email address.
    #[serde(default)]
    pub email: String,
    /// `credits` or `none` (C1/C7).
    #[serde(default)]
    pub plan: String,
    /// Voice minutes left; `-1` means unlimited.
    #[serde(default)]
    pub mins_left: i64,
    /// Prepaid USD balance in integer cents; may be negative after an overrun.
    /// Defaults to 0 so older servers still parse.
    #[serde(default)]
    pub balance_cents: i64,
    /// Price of one voice minute in integer cents. Defaults to 0 so older
    /// servers still parse.
    #[serde(default)]
    pub cents_per_minute: i64,
    /// Notice version the user accepted; 0 means none.
    #[serde(default)]
    pub notice_version: i64,
    /// Registered devices.
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
}

/// `POST /api/device/revoke` request.
#[derive(Debug, Serialize)]
struct RevokeRequest<'a> {
    device_id: &'a str,
}

/// `GET /api/notice` response (C5).
#[derive(Debug, Clone, Deserialize)]
pub struct NoticeResponse {
    /// Current notice version.
    pub version: i64,
    /// Human-readable notice URL.
    pub url: String,
    /// Markdown notice URL, suitable for the terminal.
    pub markdown_url: String,
}

/// `POST /api/notice/accept` request (C5).
#[derive(Debug, Serialize)]
struct AcceptNoticeRequest {
    version: i64,
}

/// `POST /api/notice/accept` response (C5).
#[derive(Debug, Clone, Deserialize)]
pub struct AcceptNoticeResponse {
    /// Accepted version.
    pub version: i64,
    /// RFC 3339 acceptance time.
    pub accepted_at: String,
    /// New access token carrying the new `ver` claim.
    pub access_token: String,
    /// Lifetime in seconds.
    pub expires_in: u64,
}

/// Async client for fox-api.
#[derive(Debug, Clone)]
pub struct ApiClient {
    http: reqwest::Client,
    base_url: String,
}

impl ApiClient {
    /// Create a client for `base_url` (for example `https://api.<domain>`).
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(platform::user_agent())
            .build()
            .unwrap_or_default();
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// Create a client with a preconfigured `reqwest::Client`.
    pub fn with_http_client(base_url: impl Into<String>, http: reqwest::Client) -> Self {
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// The API base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    async fn send_json<T>(&self, request: reqwest::RequestBuilder) -> Result<T, ApiError>
    where
        T: serde::de::DeserializeOwned,
    {
        let response = request.send().await?;
        let status = response.status();
        let body = response.bytes().await?;
        if status.is_success() {
            decode_body(&body)
        } else {
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// `POST /api/device/code` (C2).
    pub async fn start_device_code(
        &self,
        request: &DeviceCodeRequest,
    ) -> Result<DeviceCodeResponse, ApiError> {
        let response = self
            .http
            .post(self.endpoint("/api/device/code"))
            .json(request)
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if status.is_success() {
            decode_body(&body)
        } else {
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// One poll of `POST /api/device/token` (C2).
    pub async fn poll_device_token(
        &self,
        device_code: &str,
    ) -> Result<DevicePollOutcome, ApiError> {
        let response = self
            .http
            .post(self.endpoint("/api/device/token"))
            .json(&DeviceTokenRequest { device_code })
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;

        if status.is_success() {
            return Ok(DevicePollOutcome::Success(decode_body(&body)?));
        }

        if status.as_u16() == 400
            && let Ok(error) = serde_json::from_slice::<ErrorBody>(&body)
        {
            return match error.error.as_str() {
                "authorization_pending" => Ok(DevicePollOutcome::Pending),
                "slow_down" => Ok(DevicePollOutcome::SlowDown),
                "access_denied" => Ok(DevicePollOutcome::AccessDenied),
                "expired_token" => Ok(DevicePollOutcome::ExpiredToken),
                _ => Err(error_from(status.as_u16(), &body)),
            };
        }

        Err(error_from(status.as_u16(), &body))
    }

    /// `POST /api/token/refresh` (C1). The new refresh token is returned to
    /// the caller so it can be stored.
    pub async fn refresh(&self, refresh_token: &str) -> Result<RefreshResponse, ApiError> {
        let response = self
            .http
            .post(self.endpoint("/api/token/refresh"))
            .json(&RefreshRequest { refresh_token })
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if status.is_success() {
            decode_body(&body)
        } else {
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// `GET /api/me` (C2).
    pub async fn me(&self, access_token: &str) -> Result<MeResponse, ApiError> {
        let request = self
            .http
            .get(self.endpoint("/api/me"))
            .bearer_auth(access_token);
        self.send_json(request).await
    }

    /// `POST /api/device/revoke` (C2).
    pub async fn revoke_device(&self, access_token: &str, device_id: &str) -> Result<(), ApiError> {
        let response = self
            .http
            .post(self.endpoint("/api/device/revoke"))
            .bearer_auth(access_token)
            .json(&RevokeRequest { device_id })
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// `GET /api/notice`, no authentication required (C5).
    pub async fn notice(&self) -> Result<NoticeResponse, ApiError> {
        let request = self.http.get(self.endpoint("/api/notice"));
        self.send_json(request).await
    }

    /// Download the markdown version of the notice from `markdown_url`.
    pub async fn download_markdown(&self, markdown_url: &str) -> Result<String, ApiError> {
        let response = self.http.get(markdown_url).send().await?;
        let status = response.status();
        let body = response.text().await?;
        if status.is_success() {
            Ok(body)
        } else {
            Err(ApiError::Status {
                status: status.as_u16(),
                code: "notice_download".to_owned(),
                message: if body.trim().is_empty() {
                    "could not download the notice".to_owned()
                } else {
                    body
                },
            })
        }
    }

    /// `POST /api/notice/accept` (C5). The response contains a new access
    /// token with the updated `ver` claim.
    pub async fn accept_notice(
        &self,
        access_token: &str,
        version: i64,
    ) -> Result<AcceptNoticeResponse, ApiError> {
        let request = self
            .http
            .post(self.endpoint("/api/notice/accept"))
            .bearer_auth(access_token)
            .json(&AcceptNoticeRequest { version });
        self.send_json(request).await
    }
}
