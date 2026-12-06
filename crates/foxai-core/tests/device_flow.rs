use std::sync::Arc;
use std::time::Duration;

use foxai_core::api::{ApiClient, DeviceCodeRequest, DevicePollOutcome};
use foxai_core::auth::{AuthError, AuthManager, PollTiming};
use foxai_core::token_store::MemoryTokenStore;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client_request() -> DeviceCodeRequest {
    DeviceCodeRequest {
        client: "fox-app/0.1.0".to_owned(),
        device_name: "Test Mac".to_owned(),
        platform: "macos-arm64".to_owned(),
    }
}

fn code_response(expires_in: u64) -> serde_json::Value {
    json!({
        "device_code": "fdc_test",
        "user_code": "WDJB-MJHT",
        "verification_uri": "https://api.test/device",
        "verification_uri_complete": "https://api.test/device?code=WDJB-MJHT",
        "expires_in": expires_in,
        "interval": 5
    })
}

fn token_response() -> serde_json::Value {
    json!({
        "access_token": "access_new",
        "expires_in": 3600,
        "refresh_token": "frt_new",
        "device_id": "device_1",
        "user": {"id": "user_1", "email": "user@example.com", "plan": "credits"}
    })
}

fn fast_polling() -> PollTiming {
    PollTiming {
        initial_interval: Some(Duration::from_millis(1)),
        slow_down_increment: Duration::from_millis(1),
    }
}

fn manager(server: &MockServer, store: Arc<MemoryTokenStore>) -> AuthManager {
    AuthManager::new(ApiClient::new(server.uri()), store)
}

#[tokio::test]
async fn device_flow_success_stores_tokens_and_caches_access_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(code_response(600)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(token_response()))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::new());
    let auth = manager(&server, store.clone());

    let code = auth
        .start_device_login(&client_request())
        .await
        .expect("start");
    assert_eq!(code.user_code, "WDJB-MJHT");

    let login = auth
        .wait_for_device_login(&code, fast_polling())
        .await
        .expect("login");
    assert_eq!(login.device_id, "device_1");
    assert_eq!(login.user.email, "user@example.com");
    assert_eq!(store.token().as_deref(), Some("frt_new"));
    assert_eq!(auth.cached_access_token().as_deref(), Some("access_new"));
}

#[tokio::test]
async fn device_flow_pending_then_slow_down_then_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(code_response(600)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "authorization_pending", "message": ""})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"error": "slow_down", "message": ""})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(token_response()))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::new());
    let auth = manager(&server, store.clone());
    let code = auth
        .start_device_login(&client_request())
        .await
        .expect("start");
    auth.wait_for_device_login(&code, fast_polling())
        .await
        .expect("login");

    let requests = server.received_requests().await.expect("requests");
    let polls = requests
        .iter()
        .filter(|request| request.url.path() == "/api/device/token")
        .count();
    assert_eq!(polls, 3, "pending and slow_down must both be retried");
    assert_eq!(store.token().as_deref(), Some("frt_new"));
}

#[tokio::test]
async fn device_flow_maps_slow_down_without_ending_the_loop() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"error": "slow_down", "message": ""})),
        )
        .mount(&server)
        .await;

    let api = ApiClient::new(server.uri());
    let outcome = api.poll_device_token("fdc_test").await.expect("poll");
    assert!(matches!(outcome, DevicePollOutcome::SlowDown));
}

#[tokio::test]
async fn device_flow_denied_stops_with_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(code_response(600)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "access_denied", "message": "denied"})),
        )
        .mount(&server)
        .await;

    let auth = manager(&server, Arc::new(MemoryTokenStore::new()));
    let code = auth
        .start_device_login(&client_request())
        .await
        .expect("start");
    let error = auth
        .wait_for_device_login(&code, fast_polling())
        .await
        .expect_err("must fail");
    assert!(matches!(error, AuthError::LoginDenied));
}

#[tokio::test]
async fn device_flow_expired_code_stops_with_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/code"))
        .respond_with(ResponseTemplate::new(200).set_body_json(code_response(600)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "expired_token", "message": "expired"})),
        )
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::new());
    let auth = manager(&server, store.clone());
    let code = auth
        .start_device_login(&client_request())
        .await
        .expect("start");
    let error = auth
        .wait_for_device_login(&code, fast_polling())
        .await
        .expect_err("must fail");
    assert!(matches!(error, AuthError::CodeExpired));
    assert_eq!(store.token(), None);
}

// -------------------------------------------------------------------------
// Driver state machine against a fake API (no network).
// -------------------------------------------------------------------------

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Mutex;

use foxai_core::api::DeviceTokenResponse;
use foxai_core::device_flow::{CancelToken, DeviceFlowApi, DeviceFlowProgress, run};

/// A fake fox-api whose poll outcomes are scripted in advance.
struct FakeApi {
    script: Mutex<VecDeque<DevicePollOutcome>>,
    polls: Mutex<Vec<String>>,
}

impl FakeApi {
    fn scripted(outcomes: Vec<DevicePollOutcome>) -> Self {
        Self {
            script: Mutex::new(outcomes.into()),
            polls: Mutex::new(Vec::new()),
        }
    }

    fn polls(&self) -> Vec<String> {
        self.polls.lock().unwrap().clone()
    }
}

impl DeviceFlowApi for FakeApi {
    fn start_device_code(
        &self,
        _request: &DeviceCodeRequest,
    ) -> impl Future<Output = Result<foxai_core::api::DeviceCodeResponse, foxai_core::api::ApiError>>
    + Send {
        std::future::ready(Err(foxai_core::api::ApiError::Decode(
            "start_device_code is not exercised by the driver tests".to_owned(),
        )))
    }

    fn poll_device_token(
        &self,
        device_code: &str,
    ) -> impl Future<Output = Result<DevicePollOutcome, foxai_core::api::ApiError>> + Send {
        self.polls.lock().unwrap().push(device_code.to_owned());
        let next = self.script.lock().unwrap().pop_front();
        std::future::ready(next.ok_or_else(|| {
            foxai_core::api::ApiError::Decode("no scripted poll outcome".to_owned())
        }))
    }
}

fn tight_polling() -> PollTiming {
    PollTiming {
        initial_interval: Some(Duration::from_millis(1)),
        slow_down_increment: Duration::from_millis(1),
    }
}

fn decoded_token() -> DeviceTokenResponse {
    serde_json::from_value(token_response()).expect("token response")
}

#[tokio::test]
async fn driver_drives_pending_slow_down_then_success() {
    let api = FakeApi::scripted(vec![
        DevicePollOutcome::Pending,
        DevicePollOutcome::SlowDown,
        DevicePollOutcome::Success(decoded_token()),
    ]);
    let progress = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&progress);
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");

    let token = run(
        &api,
        &code,
        tight_polling(),
        &CancelToken::new(),
        move |event| {
            recorder.lock().unwrap().push(event);
        },
    )
    .await
    .expect("approved");

    assert_eq!(token.access_token, "access_new");
    assert_eq!(api.polls(), vec!["fdc_test"; 3]);
    assert_eq!(
        *progress.lock().unwrap(),
        vec![DeviceFlowProgress::Pending, DeviceFlowProgress::SlowDown]
    );
}

#[tokio::test]
async fn driver_stops_when_the_user_denies() {
    let api = FakeApi::scripted(vec![DevicePollOutcome::AccessDenied]);
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");

    let error = run(&api, &code, tight_polling(), &CancelToken::new(), |_| {})
        .await
        .expect_err("denied");
    assert!(matches!(error, AuthError::LoginDenied));
    assert_eq!(api.polls().len(), 1, "a denial is not retried");
}

#[tokio::test]
async fn driver_stops_when_the_server_expires_the_token() {
    let api = FakeApi::scripted(vec![DevicePollOutcome::ExpiredToken]);
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");

    let error = run(&api, &code, tight_polling(), &CancelToken::new(), |_| {})
        .await
        .expect_err("expired");
    assert!(matches!(error, AuthError::CodeExpired));
    assert_eq!(api.polls().len(), 1);
}

#[tokio::test]
async fn driver_fails_without_polling_when_the_code_already_expired() {
    let api = FakeApi::scripted(Vec::new());
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(0)).expect("code");

    let error = run(&api, &code, tight_polling(), &CancelToken::new(), |_| {})
        .await
        .expect_err("expired");
    assert!(matches!(error, AuthError::CodeExpired));
    assert!(api.polls().is_empty());
}

#[tokio::test]
async fn an_already_cancelled_token_stops_before_the_first_poll() {
    let api = FakeApi::scripted(vec![DevicePollOutcome::Pending]);
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");
    let cancel = CancelToken::new();
    cancel.cancel();

    let error = run(&api, &code, tight_polling(), &cancel, |_| {})
        .await
        .expect_err("cancelled");
    assert!(matches!(error, AuthError::Cancelled));
    assert!(api.polls().is_empty());
}

#[tokio::test]
async fn cancel_interrupts_the_wait_before_the_next_poll() {
    let api = FakeApi::scripted(vec![DevicePollOutcome::Success(decoded_token())]);
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");
    let cancel = Arc::new(CancelToken::new());
    let trigger = Arc::clone(&cancel);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        trigger.cancel();
    });
    let slow = PollTiming {
        initial_interval: Some(Duration::from_secs(2)),
        slow_down_increment: Duration::from_secs(5),
    };

    let error = run(&api, &code, slow, &cancel, |_| {})
        .await
        .expect_err("cancelled");
    assert!(matches!(error, AuthError::Cancelled));
    assert!(api.polls().is_empty(), "the cancel beat the 2 s interval");
}

#[tokio::test]
async fn cancellable_login_stores_tokens_exactly_like_login() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/device/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(token_response()))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::new());
    let auth = manager(&server, store.clone());
    let code: foxai_core::api::DeviceCodeResponse =
        serde_json::from_value(code_response(600)).expect("code");

    let login = auth
        .wait_for_device_login_cancellable(&code, fast_polling(), &CancelToken::new(), |_| {})
        .await
        .expect("login");
    assert_eq!(login.device_id, "device_1");
    assert_eq!(store.token().as_deref(), Some("frt_new"));
    assert_eq!(auth.cached_access_token().as_deref(), Some("access_new"));
}
