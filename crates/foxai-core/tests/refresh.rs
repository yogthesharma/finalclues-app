use std::sync::Arc;

use foxai_core::api::ApiClient;
use foxai_core::auth::{AuthError, AuthManager};
use foxai_core::token_store::MemoryTokenStore;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn refresh_stores_the_rotated_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access_rotated",
            "expires_in": 3600,
            "refresh_token": "frt_rotated"
        })))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());

    let token = auth.refresh_access_token().await.expect("refresh");
    assert_eq!(token, "access_rotated");
    assert_eq!(
        store.token().as_deref(),
        Some("frt_rotated"),
        "the old refresh token must be replaced"
    );
    assert_eq!(
        auth.cached_access_token().as_deref(),
        Some("access_rotated")
    );
}

#[tokio::test]
async fn refresh_401_deletes_the_token_and_asks_for_login() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "token_reused",
            "message": "refresh token already used"
        })))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_stale"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());

    let error = auth.refresh_access_token().await.expect_err("must fail");
    assert!(matches!(error, AuthError::SessionExpired));
    assert!(error.to_string().contains("foxai login"));
    assert_eq!(store.token(), None, "the rejected token must be deleted");
}

#[tokio::test]
async fn cached_access_token_is_used_without_a_request() {
    let server = MockServer::start().await;
    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store);

    auth.set_access_token("access_cached", 3600);
    assert_eq!(auth.access_token().await.expect("cached"), "access_cached");
}

#[tokio::test]
async fn no_stored_token_reports_not_logged_in() {
    let server = MockServer::start().await;
    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::new()),
    );

    let error = auth.access_token().await.expect_err("must fail");
    assert!(matches!(error, AuthError::NotLoggedIn));
}
