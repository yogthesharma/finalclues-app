use std::sync::Arc;

use foxai_core::api::ApiClient;
use foxai_core::auth::{AuthError, AuthManager};
use foxai_core::token_store::MemoryTokenStore;
use serde_json::json;
use wiremock::matchers::{header, method, path};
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
    assert!(error.to_string().contains("finalclues login"));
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
async fn me_401_refreshes_once_and_retries() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/me"))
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
        .and(path("/api/me"))
        .and(header("authorization", "Bearer access_new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "u1",
            "email": "a@b.c",
            "plan": "credits",
            "mins_left": 10,
            "notice_version": 2,
            "devices": []
        })))
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());
    auth.set_access_token("access_stale", 3600);

    let me = auth.me().await.expect("me retries after refresh");
    assert_eq!(me.email, "a@b.c");
    assert_eq!(
        store.token().as_deref(),
        Some("frt_new"),
        "the refresh token must be rotated, not deleted"
    );
    assert_eq!(auth.cached_access_token().as_deref(), Some("access_new"));
}

#[tokio::test]
async fn me_401_after_refresh_keeps_the_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/me"))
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

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(server.uri()), store.clone());
    auth.set_access_token("access_stale", 3600);

    let error = auth.me().await.expect_err("the retried request also fails");
    assert!(
        matches!(error, AuthError::Api(_)),
        "a 401 from the retry is not a session expiry: {error}"
    );
    assert_eq!(
        store.token().as_deref(),
        Some("frt_new"),
        "the valid refresh token must not be deleted"
    );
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

#[test]
fn clear_tokens_deletes_the_refresh_token_without_revoking() {
    // No mock server is mounted: a revoke request would fail or hang, so this
    // also proves `clear_tokens` makes no network call (C8 §6).
    let store = Arc::new(MemoryTokenStore::with_token("frt_still"));
    let auth = AuthManager::new(ApiClient::new("http://unused.invalid"), store.clone());
    auth.set_access_token("access_cached", 3600);

    auth.clear_tokens().expect("clear");

    assert_eq!(store.token(), None, "the refresh token must be deleted");
    assert_eq!(
        auth.cached_access_token(),
        None,
        "the cached token is forgotten"
    );
}

/// fox-api revokes the device when a rotated refresh token is used twice, so
/// concurrent callers right after sign-in must share one refresh.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_callers_refresh_only_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(150))
                .set_body_json(json!({
                    "access_token": "access_once",
                    "expires_in": 3600,
                    "refresh_token": "frt_next"
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_first"));
    let auth = Arc::new(AuthManager::new(
        ApiClient::new(server.uri()),
        store.clone(),
    ));

    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let auth = auth.clone();
            tokio::spawn(async move { auth.access_token().await })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.unwrap().expect("token"), "access_once");
    }
    assert_eq!(store.token().as_deref(), Some("frt_next"));
    server.verify().await;
}
