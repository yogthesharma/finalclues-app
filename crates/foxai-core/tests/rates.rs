//! `GET /api/billing/rates` (C7 v3): parsing, fallback errors and refresh.

use std::sync::Arc;

use foxai_core::api::{ApiClient, ApiError};
use foxai_core::auth::{AuthError, AuthManager};
use foxai_core::token_store::MemoryTokenStore;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn rates_parse_the_bearer_shape_with_the_cached_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/billing/rates"))
        .and(header("authorization", "Bearer access_cached"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "assist_cents_per_min": 8,
            "notes_cents_per_min": 3,
            "mins_left_assist": 52,
            "mins_left_notes": 140,
            "plan": {
                "code": "daily", "name": "Daily", "price_cents": 1500,
                "status": "active",
                "period_start": "2026-12-01T00:00:00Z",
                "period_end": "2027-01-01T00:00:00Z",
                "allowances_remaining": {
                    "assist_seconds": 5400, "notes_seconds": 90000,
                    "agent_questions": 197
                }
            },
            "plans_enabled": true
        })))
        .mount(&server)
        .await;

    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::with_token("frt_old")),
    );
    auth.set_access_token("access_cached", 3600);

    let rates = auth.billing_rates().await.expect("rates");
    assert_eq!(rates.assist_cents_per_min, Some(8));
    assert_eq!(rates.notes_cents_per_min, Some(3));
    assert_eq!(rates.mins_left_assist, Some(52));
    assert_eq!(rates.mins_left_notes, Some(140));
    assert!(rates.plans_enabled);
    let plan = rates.plan.expect("plan");
    assert_eq!(plan.code, "daily");
    assert_eq!(
        plan.allowances_remaining.expect("allowances").notes_seconds,
        90000
    );
}

#[tokio::test]
async fn rates_404_is_a_silent_fallback_and_keeps_the_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/billing/rates"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": "not_found",
            "message": "no route"
        })))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());
    auth.set_access_token("access_cached", 3600);

    let error = auth.billing_rates().await.expect_err("404 must fail");
    match error {
        AuthError::Api(ApiError::Status { status, code, .. }) => {
            assert_eq!(status, 404);
            assert_eq!(code, "not_found");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(
        store.token().as_deref(),
        Some("frt_old"),
        "an old server without the route must not sign the user out"
    );
}

#[tokio::test]
async fn rates_401_refreshes_once_and_retries() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/billing/rates"))
        .and(header("authorization", "Bearer access_stale"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "invalid_token",
            "message": "access token expired"
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access_new",
            "expires_in": 3600,
            "refresh_token": "frt_new"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/billing/rates"))
        .and(header("authorization", "Bearer access_new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "assist_cents_per_min": 8,
            "notes_cents_per_min": 3,
            "mins_left_assist": 52,
            "mins_left_notes": 140,
            "plan": null,
            "plans_enabled": false
        })))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());
    auth.set_access_token("access_stale", 3600);

    let rates = auth
        .billing_rates()
        .await
        .expect("rates retry after refresh");
    assert_eq!(rates.mins_left_notes, Some(140));
    assert_eq!(
        store.token().as_deref(),
        Some("frt_new"),
        "the refresh token must be rotated, not deleted"
    );
    assert_eq!(auth.cached_access_token().as_deref(), Some("access_new"));
}

#[tokio::test]
async fn malformed_rates_are_a_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/billing/rates"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;

    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::with_token("frt_old")),
    );
    auth.set_access_token("access_cached", 3600);

    let error = auth.billing_rates().await.expect_err("malformed must fail");
    assert!(matches!(error, AuthError::Api(ApiError::Decode(_))));
}
