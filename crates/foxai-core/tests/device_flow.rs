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
