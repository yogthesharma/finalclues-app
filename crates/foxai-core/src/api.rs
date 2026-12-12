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

    /// True for `404`: the object does not exist (any more) for this account.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Status { status: 404, .. })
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
    /// Refresh token, to be stored in the credentials file.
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

/// One cloud folder in `GET /api/meetings/folders` (C9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CloudFolder {
    /// Folder UUID.
    #[serde(default)]
    pub id: String,
    /// Human name.
    #[serde(default)]
    pub name: String,
    /// True for a hidden auto folder.
    #[serde(default)]
    pub auto: bool,
    /// `"on"` or `"off"`; defaults to `"on"` on older servers.
    #[serde(default)]
    pub memory_mode: String,
    /// Retention in days; `null` keeps transcripts until deleted.
    #[serde(default)]
    pub retention_days: Option<i64>,
    /// Archived folders are hidden from the list by default.
    #[serde(default)]
    pub archived: bool,
    /// RFC 3339 creation time.
    #[serde(default)]
    pub created: Option<String>,
    /// Meetings currently in the folder.
    #[serde(default)]
    pub meeting_count: i64,
    /// RFC 3339 time of the newest meeting, when there is one.
    #[serde(default)]
    pub last_meeting_at: Option<String>,
}

impl CloudFolder {
    /// The memory mode the folder has (`on` when the server omits it).
    pub fn memory_mode(&self) -> &str {
        if self.memory_mode.is_empty() {
            "on"
        } else {
            &self.memory_mode
        }
    }
}

/// `GET /api/meetings/folders` response (C9).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FoldersResponse {
    /// Folders in activity order.
    #[serde(default)]
    pub folders: Vec<CloudFolder>,
    /// Page number, `1` when an older server omits it.
    #[serde(default)]
    pub page: u32,
    /// Page size, `0` when an older server omits it.
    #[serde(default)]
    pub page_size: u32,
    /// Total number of folders matching the query.
    #[serde(default)]
    pub total: i64,
}

/// One transcript segment in `GET /api/meetings/{id}` (C9).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudSegment {
    /// Backend turn id.
    #[serde(default)]
    pub turn_id: String,
    /// The transcribed words.
    #[serde(default)]
    pub text: String,
    /// RFC 3339 time the segment was stored.
    #[serde(default)]
    pub at: Option<String>,
}

/// One answer in `GET /api/meetings/{id}` (C9).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudAnswer {
    /// Turn the answer belongs to.
    #[serde(default)]
    pub turn_id: String,
    /// Overlay view (`say`, `workflow`, `code`, `qa`, …).
    #[serde(default)]
    pub view: String,
    /// Final markdown.
    #[serde(default)]
    pub markdown: String,
    /// RFC 3339 time the answer was stored.
    #[serde(default)]
    pub at: Option<String>,
}

/// A cloud meeting, as `GET /api/meetings` lists it and `GET /api/meetings/{id}`
/// returns it (C9). The detail carries the transcript and answers; the list
/// leaves both empty.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudMeeting {
    /// Meeting UUID.
    #[serde(default)]
    pub id: String,
    /// Folder the meeting belongs to (always present).
    #[serde(default)]
    pub folder_id: String,
    /// Title the app sent.
    #[serde(default)]
    pub title: String,
    /// AI title from `topic` events.
    #[serde(default)]
    pub ai_title: String,
    /// Detected call app, for example `zoom`.
    #[serde(default)]
    pub source_app: String,
    /// RFC 3339 start time.
    #[serde(default)]
    pub started: Option<String>,
    /// RFC 3339 end time, when the meeting ended.
    #[serde(default)]
    pub ended: Option<String>,
    /// `"live"` or `"ended"`.
    #[serde(default)]
    pub status: String,
    /// True while the server still builds the meeting digest.
    #[serde(default)]
    pub digest_pending: bool,
    /// Transcript segments the server holds.
    #[serde(default)]
    pub segment_count: i64,
    /// Answers the server holds.
    #[serde(default)]
    pub answer_count: i64,
    /// Full transcript, oldest first (detail only).
    #[serde(default)]
    pub segments: Vec<CloudSegment>,
    /// Answers, oldest first (detail only).
    #[serde(default)]
    pub answers: Vec<CloudAnswer>,
}

/// `GET /api/meetings` response (C9).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MeetingsResponse {
    /// Meetings, newest first.
    #[serde(default)]
    pub meetings: Vec<CloudMeeting>,
    /// Page number, `1` when an older server omits it.
    #[serde(default)]
    pub page: u32,
    /// Page size, `0` when an older server omits it.
    #[serde(default)]
    pub page_size: u32,
    /// Total number of meetings matching the query.
    #[serde(default)]
    pub total: i64,
}

/// The largest page fox-api accepts (`MAX_PAGE_SIZE` in `meetings/api.py`).
pub const MAX_PAGE_SIZE: u32 = 100;

/// Safety stop for the page loops; far above any real account.
const MAX_PAGES: u32 = 1_000;

#[derive(Debug, Serialize)]
struct FolderCreateRequest<'a> {
    name: &'a str,
}

#[derive(Debug, Serialize)]
struct FolderPatchRequest<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_mode: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct SaveAsFolderRequest<'a> {
    name: &'a str,
}

#[derive(Debug, Serialize)]
struct MeetingPatchRequest<'a> {
    title: &'a str,
}

#[derive(Debug, Serialize)]
struct MoveMeetingRequest<'a> {
    folder_id: &'a str,
}

/// The two credit buckets from `GET /api/billing/rates` (C7 v4).
///
/// `total` is `plan + max(pack, 0)`; `unlimited` is true for an account whose
/// plan never runs out. Every field defaults to zero so an older server that
/// omits `credits` still parses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CreditsBalance {
    /// Total spendable credits (`plan + max(pack, 0)`).
    #[serde(default)]
    pub total: i64,
    /// Credits granted by the current subscription period.
    #[serde(default)]
    pub plan: i64,
    /// Credits in the never-expiring pack bucket (may be negative after debt).
    #[serde(default)]
    pub pack: i64,
    /// True when the plan has unlimited credits.
    #[serde(default)]
    pub unlimited: bool,
}

/// Per-mode billing rates from `GET /api/billing/rates` (C7 v3/v4).
///
/// Every numeric value is optional: an older server (`404`) or a response
/// without a published rate must lead the app to show no rate text rather than
/// guess one. `plan` is `null` while `PLANS_ENABLED` is off. C7 v4 adds the
/// `credits` buckets and the `*_credits_per_min` rates; the older
/// `*_cents_per_min` fields are kept so an already-installed app still reads
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BillingRates {
    /// `"credits"` on a v4 server; absent on older ones.
    #[serde(default)]
    pub unit: Option<String>,
    /// The caller's credit buckets (C7 v4).
    #[serde(default)]
    pub credits: Option<CreditsBalance>,
    /// Assist credits per minute (C7 v4).
    #[serde(default)]
    pub assist_credits_per_min: Option<i64>,
    /// Notes credits per minute (C7 v4).
    #[serde(default)]
    pub notes_credits_per_min: Option<i64>,
    /// Assist cents per minute (C7 v3; kept for older servers).
    #[serde(default)]
    pub assist_cents_per_min: Option<i64>,
    /// Notes cents per minute (C7 v3; kept for older servers).
    #[serde(default)]
    pub notes_cents_per_min: Option<i64>,
    /// Assist minutes left from the balance (`-1` unlimited).
    #[serde(default)]
    pub mins_left_assist: Option<i64>,
    /// Notes minutes left from the balance (`-1` unlimited).
    #[serde(default)]
    pub mins_left_notes: Option<i64>,
    /// The active plan summary, or `None` when plans are off.
    #[serde(default)]
    pub plan: Option<BillingPlanSummary>,
    /// True when plans/allowances are enabled server-side.
    #[serde(default)]
    pub plans_enabled: bool,
}

/// `plan` in `GET /api/billing/rates` (C7 v3/v4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BillingPlanSummary {
    /// Plan code, for example `plus`.
    #[serde(default)]
    pub code: String,
    /// Human name.
    #[serde(default)]
    pub name: String,
    /// Monthly price in integer cents.
    #[serde(default)]
    pub price_cents: i64,
    /// Credits granted each period (C7 v4).
    #[serde(default)]
    pub monthly_credits: Option<i64>,
    /// Subscription status.
    #[serde(default)]
    pub status: Option<String>,
    /// RFC 3339 period start.
    #[serde(default)]
    pub period_start: Option<String>,
    /// RFC 3339 period end.
    #[serde(default)]
    pub period_end: Option<String>,
    /// True when the plan ends at the period end (C7 v4).
    #[serde(default)]
    pub cancel_at_period_end: bool,
    /// Allowance seconds and agent questions left in this period.
    #[serde(default)]
    pub allowances_remaining: Option<BillingAllowancesRemaining>,
}

/// `allowances_remaining` in the rates `plan` (C7 v3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BillingAllowancesRemaining {
    /// Assist allowance seconds left.
    #[serde(default)]
    pub assist_seconds: i64,
    /// Notes allowance seconds left.
    #[serde(default)]
    pub notes_seconds: i64,
    /// Agent questions left.
    #[serde(default)]
    pub agent_questions: i64,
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

    /// `GET /api/billing/rates` (C7 v3, Bearer mount).
    ///
    /// Read-only. Callers treat any error (`404` from an older server, `401`,
    /// a malformed body) as "no rates published" and show no hint.
    pub async fn billing_rates(&self, access_token: &str) -> Result<BillingRates, ApiError> {
        let request = self
            .http
            .get(self.endpoint("/api/billing/rates"))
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

    /// `GET /api/meetings/folders`, one page (C9, C1 Bearer mount). Hidden auto
    /// folders are included so a saved-as-folder meeting can find its cloud
    /// folder.
    pub async fn folders_page(
        &self,
        access_token: &str,
        page: u32,
        page_size: u32,
    ) -> Result<FoldersResponse, ApiError> {
        let request = self
            .http
            .get(self.endpoint(&format!(
                "/api/meetings/folders?include_auto=true&page={page}&page_size={page_size}"
            )))
            .bearer_auth(access_token);
        self.send_json(request).await
    }

    /// Every cloud folder, including hidden auto folders, by paging through
    /// `GET /api/meetings/folders` until the server runs out.
    ///
    /// The pull reconciles the whole account, so a first page only would let
    /// folders past the first page look deleted.
    pub async fn all_folders(&self, access_token: &str) -> Result<Vec<CloudFolder>, ApiError> {
        let mut folders = Vec::new();
        for page in 1..=MAX_PAGES {
            let response = self.folders_page(access_token, page, MAX_PAGE_SIZE).await?;
            let received = response.folders.len();
            folders.extend(response.folders);
            if received < MAX_PAGE_SIZE as usize
                || (response.total > 0 && folders.len() as i64 >= response.total)
            {
                break;
            }
        }
        Ok(folders)
    }

    /// `GET /api/meetings`, one page (C9), newest first.
    pub async fn meetings_page(
        &self,
        access_token: &str,
        page: u32,
        page_size: u32,
    ) -> Result<MeetingsResponse, ApiError> {
        let request = self
            .http
            .get(self.endpoint(&format!("/api/meetings?page={page}&page_size={page_size}")))
            .bearer_auth(access_token);
        self.send_json(request).await
    }

    /// Every cloud meeting, by paging through `GET /api/meetings`.
    pub async fn all_meetings(&self, access_token: &str) -> Result<Vec<CloudMeeting>, ApiError> {
        let mut meetings = Vec::new();
        for page in 1..=MAX_PAGES {
            let response = self
                .meetings_page(access_token, page, MAX_PAGE_SIZE)
                .await?;
            let received = response.meetings.len();
            meetings.extend(response.meetings);
            if received < MAX_PAGE_SIZE as usize
                || (response.total > 0 && meetings.len() as i64 >= response.total)
            {
                break;
            }
        }
        Ok(meetings)
    }

    /// `POST /api/meetings/folders` (C9).
    pub async fn create_folder(
        &self,
        access_token: &str,
        name: &str,
    ) -> Result<CloudFolder, ApiError> {
        let request = self
            .http
            .post(self.endpoint("/api/meetings/folders"))
            .bearer_auth(access_token)
            .json(&FolderCreateRequest { name });
        self.send_json(request).await
    }

    /// `PATCH /api/meetings/folders/{id}` (C9). `memory_mode` is sent when the
    /// caller changed the per-folder switch; C9 documents `name` only, so an
    /// older server simply ignores the extra field.
    pub async fn rename_folder(
        &self,
        access_token: &str,
        id: &str,
        name: &str,
        memory_mode: Option<&str>,
    ) -> Result<CloudFolder, ApiError> {
        let request = self
            .http
            .patch(self.endpoint(&format!("/api/meetings/folders/{id}")))
            .bearer_auth(access_token)
            .json(&FolderPatchRequest { name, memory_mode });
        self.send_json(request).await
    }

    /// `DELETE /api/meetings/folders/{id}` (C9). Meetings are moved by the
    /// server, never deleted.
    pub async fn delete_folder(&self, access_token: &str, id: &str) -> Result<(), ApiError> {
        let response = self
            .http
            .delete(self.endpoint(&format!("/api/meetings/folders/{id}")))
            .bearer_auth(access_token)
            .send()
            .await?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            let body = response.bytes().await?;
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// `POST /api/meetings/folders/{id}/save-as-folder` (C9).
    pub async fn save_folder_as_folder(
        &self,
        access_token: &str,
        id: &str,
        name: &str,
    ) -> Result<CloudFolder, ApiError> {
        let request = self
            .http
            .post(self.endpoint(&format!("/api/meetings/folders/{id}/save-as-folder")))
            .bearer_auth(access_token)
            .json(&SaveAsFolderRequest { name });
        self.send_json(request).await
    }

    /// `GET /api/meetings/{id}` (C9) with its full transcript and answers.
    /// Used by the pull to import a meeting the website created and by
    /// "save as folder" to find the auto folder a meeting streamed into.
    pub async fn meeting(&self, access_token: &str, id: &str) -> Result<CloudMeeting, ApiError> {
        let request = self
            .http
            .get(self.endpoint(&format!("/api/meetings/{id}")))
            .bearer_auth(access_token);
        self.send_json(request).await
    }

    /// `POST /api/meetings/{id}/move` (C9): move a meeting to another folder.
    pub async fn move_meeting(
        &self,
        access_token: &str,
        id: &str,
        folder_id: &str,
    ) -> Result<CloudMeeting, ApiError> {
        let request = self
            .http
            .post(self.endpoint(&format!("/api/meetings/{id}/move")))
            .bearer_auth(access_token)
            .json(&MoveMeetingRequest { folder_id });
        self.send_json(request).await
    }

    /// `DELETE /api/meetings/{id}` (C9). A `404` is reported through
    /// [`ApiError::is_not_found`] so the caller can treat an already deleted
    /// meeting as success.
    pub async fn delete_meeting(&self, access_token: &str, id: &str) -> Result<(), ApiError> {
        let response = self
            .http
            .delete(self.endpoint(&format!("/api/meetings/{id}")))
            .bearer_auth(access_token)
            .send()
            .await?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            let body = response.bytes().await?;
            Err(error_from(status.as_u16(), &body))
        }
    }

    /// `PATCH /api/meetings/{id}` (C9): rename a meeting; returns the meeting.
    pub async fn rename_meeting(
        &self,
        access_token: &str,
        id: &str,
        title: &str,
    ) -> Result<CloudMeeting, ApiError> {
        let request = self
            .http
            .patch(self.endpoint(&format!("/api/meetings/{id}")))
            .bearer_auth(access_token)
            .json(&MeetingPatchRequest { title });
        self.send_json(request).await
    }
}

#[cfg(test)]
mod tests {
    use super::BillingRates;

    #[test]
    fn billing_rates_parse_the_bearer_shape_and_tolerate_a_null_plan() {
        // C7 v3 with PLANS_ENABLED off: plan is null but the rates and
        // minutes still describe the caller's balance.
        let rates: BillingRates = serde_json::from_str(
            r#"{"assist_cents_per_min": 8, "notes_cents_per_min": 3,
                "mins_left_assist": 52, "mins_left_notes": 140,
                "plan": null, "plans_enabled": false}"#,
        )
        .expect("rates parse");
        assert_eq!(rates.assist_cents_per_min, Some(8));
        assert_eq!(rates.notes_cents_per_min, Some(3));
        assert_eq!(rates.mins_left_assist, Some(52));
        assert_eq!(rates.mins_left_notes, Some(140));
        assert_eq!(rates.plan, None);
        assert!(!rates.plans_enabled);

        // A subscribed plan carries the allowance read model.
        let subscribed: BillingRates = serde_json::from_str(
            r#"{"assist_cents_per_min": 8, "notes_cents_per_min": 3,
                "mins_left_assist": 52, "mins_left_notes": 140,
                "plan": {"code": "daily", "name": "Daily", "price_cents": 1500,
                         "status": "active", "period_start": "2026-12-01T00:00:00Z",
                         "period_end": "2027-01-01T00:00:00Z",
                         "allowances_remaining": {"assist_seconds": 5400,
                                                  "notes_seconds": 90000,
                                                  "agent_questions": 197}},
                "plans_enabled": true}"#,
        )
        .expect("subscribed rates parse");
        let plan = subscribed.plan.expect("plan");
        assert_eq!(plan.code, "daily");
        assert_eq!(
            plan.allowances_remaining.expect("allowances").notes_seconds,
            90000
        );

        // An older/minimal response has no rate fields at all.
        let bare: BillingRates =
            serde_json::from_str(r#"{"plans_enabled": false, "plan": null}"#).expect("bare");
        assert_eq!(bare.assist_cents_per_min, None);
        assert_eq!(bare.mins_left_notes, None);
        assert_eq!(bare.credits, None);
        assert_eq!(bare.assist_credits_per_min, None);
    }

    #[test]
    fn billing_rates_parse_the_credits_v4_shape() {
        // C7 v4: credits everywhere, the new per-minute rates and a plan with
        // `monthly_credits` / `cancel_at_period_end`.
        let rates: BillingRates = serde_json::from_str(
            r#"{"unit": "credits",
                "credits": {"total": 2450, "plan": 1950, "pack": 500},
                "assist_credits_per_min": 8, "notes_credits_per_min": 3,
                "mins_left_assist": 306, "mins_left_notes": 816,
                "plan": {"code": "plus", "name": "Plus", "monthly_credits": 2000,
                         "period_end": "2027-01-01T00:00:00Z",
                         "cancel_at_period_end": false}}"#,
        )
        .expect("credits v4 rates parse");
        assert_eq!(rates.unit.as_deref(), Some("credits"));
        let credits = rates.credits.expect("credits");
        assert_eq!(credits.total, 2450);
        assert_eq!(credits.plan, 1950);
        assert_eq!(credits.pack, 500);
        assert!(!credits.unlimited);
        assert_eq!(rates.assist_credits_per_min, Some(8));
        assert_eq!(rates.notes_credits_per_min, Some(3));
        assert_eq!(rates.mins_left_assist, Some(306));
        let plan = rates.plan.expect("plan");
        assert_eq!(plan.code, "plus");
        assert_eq!(plan.monthly_credits, Some(2000));
        assert!(!plan.cancel_at_period_end);

        // A v4 response without a subscription keeps the credit buckets.
        let no_plan: BillingRates = serde_json::from_str(
            r#"{"unit": "credits",
                "credits": {"total": 100, "plan": 0, "pack": 100},
                "assist_credits_per_min": 8, "notes_credits_per_min": 3,
                "plan": null}"#,
        )
        .expect("no-plan credits parse");
        assert_eq!(no_plan.credits.expect("credits").total, 100);
        assert_eq!(no_plan.plan, None);
        assert_eq!(no_plan.assist_cents_per_min, None);
    }
}
