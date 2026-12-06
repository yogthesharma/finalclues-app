use std::sync::Arc;

use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::token_store::MemoryTokenStore;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn notice_is_public_and_accept_rotates_the_access_token() {
    let server = MockServer::start().await;
    let markdown_url = format!("{}/notice/v2.md", server.uri());
    Mock::given(method("GET"))
        .and(path("/api/notice"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "version": 2,
            "url": "https://fox.test/notice/v2",
            "markdown_url": markdown_url
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/notice/v2.md"))
        .respond_with(ResponseTemplate::new(200).set_body_string("# Notice v2\n\nText."))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/notice/accept"))
        .and(header("authorization", "Bearer access_old"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "version": 2,
            "accepted_at": "2026-12-06T10:00:00Z",
            "access_token": "access_after_accept",
            "expires_in": 3600
        })))
        .mount(&server)
        .await;

    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::with_token("frt_old")),
    );
    auth.set_access_token("access_old", 3600);

    let notice = auth.api().notice().await.expect("notice");
    assert_eq!(notice.version, 2);
    let markdown = auth
        .api()
        .download_markdown(&notice.markdown_url)
        .await
        .expect("markdown");
    assert!(markdown.contains("Notice v2"));

    let accepted = auth.accept_notice(notice.version).await.expect("accept");
    assert_eq!(accepted.version, 2);
    assert_eq!(
        auth.cached_access_token().as_deref(),
        Some("access_after_accept"),
        "the token carrying the new ver claim must be cached"
    );
}

#[tokio::test]
async fn accepting_the_wrong_version_is_a_server_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/notice/accept"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": "wrong_version",
            "message": "current notice version is 3"
        })))
        .mount(&server)
        .await;

    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::with_token("frt_old")),
    );
    auth.set_access_token("access_old", 3600);

    let error = auth.accept_notice(1).await.expect_err("must fail");
    let message = error.to_string();
    assert!(message.contains("wrong_version"));
    assert!(message.contains("current notice version is 3"));
}
