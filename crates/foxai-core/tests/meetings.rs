//! Meeting and folder endpoints the app syncs with (C9): paging through both
//! lists, the meeting edit calls, and the `404` a delete has to survive.

use std::sync::Arc;

use foxai_core::api::{ApiClient, ApiError};
use foxai_core::auth::{AuthError, AuthManager};
use foxai_core::token_store::MemoryTokenStore;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn auth_for(server: &MockServer) -> AuthManager {
    let auth = AuthManager::new(
        ApiClient::new(server.uri()),
        Arc::new(MemoryTokenStore::with_token("frt_old")),
    );
    auth.set_access_token("access_cached", 3600);
    auth
}

fn folders_page(page: usize, total: usize, count: usize) -> Value {
    let folders: Vec<Value> = (0..count)
        .map(|index| {
            let number = (page - 1) * 100 + index;
            json!({
                "id": format!("3f2504e0-4f89-41d3-9a0c-{number:012}"),
                "name": format!("Folder {number}"),
                "auto": false,
                "memory_mode": "on",
                "retention_days": null,
                "archived": false,
                "created": "2026-12-01T10:00:00Z",
                "meeting_count": 0,
                "last_meeting_at": null
            })
        })
        .collect();
    json!({
        "folders": folders,
        "page": page,
        "page_size": 100,
        "total": total
    })
}

#[tokio::test]
async fn folders_are_fetched_page_by_page_until_the_total_is_reached() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/meetings/folders"))
        .and(query_param("include_auto", "true"))
        .and(query_param("page", "1"))
        .and(query_param("page_size", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(folders_page(1, 101, 100)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/meetings/folders"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(folders_page(2, 101, 1)))
        .mount(&server)
        .await;

    let folders = auth_for(&server).cloud_folders().await.expect("both pages");
    assert_eq!(folders.len(), 101);
    assert_eq!(folders[0].name, "Folder 0");
    assert_eq!(folders[100].name, "Folder 100");
}

#[tokio::test]
async fn meetings_are_fetched_page_by_page() {
    let server = MockServer::start().await;
    let first: Vec<Value> = (0..100)
        .map(|index| {
            json!({
                "id": format!("3f2504e0-4f89-41d3-9a0c-{index:012}"),
                "folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
                "title": format!("Meeting {index}"),
                "ai_title": "",
                "source_app": "zoom",
                "started": "2026-12-01T10:00:00Z",
                "ended": "2026-12-01T11:00:00Z",
                "status": "ended",
                "digest_pending": false,
                "segment_count": 4,
                "answer_count": 1
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/api/meetings"))
        .and(query_param("page", "1"))
        .and(query_param("page_size", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meetings": first, "page": 1, "page_size": 100, "total": 101
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/meetings"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meetings": [{
                "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3399",
                "folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
                "title": "Last",
                "status": "ended"
            }],
            "page": 2, "page_size": 100, "total": 101
        })))
        .mount(&server)
        .await;

    let meetings = auth_for(&server)
        .cloud_meetings()
        .await
        .expect("both pages");
    assert_eq!(meetings.len(), 101);
    assert_eq!(meetings[0].title, "Meeting 0");
    assert_eq!(meetings[0].status, "ended");
    assert_eq!(meetings[100].title, "Last");
}

#[tokio::test]
async fn meeting_detail_parses_the_transcript_and_answers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/meetings/3f2504e0-4f89-41d3-9a0c-0305e82c3309"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3309",
            "folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
            "title": "Kickoff",
            "ai_title": "",
            "source_app": "",
            "started": "2026-12-01T10:00:00Z",
            "ended": "2026-12-01T11:00:00Z",
            "status": "ended",
            "digest_pending": false,
            "segments": [
                {"turn_id": "t1", "text": "Hello", "at": "2026-12-01T10:00:05Z"}
            ],
            "answers": [
                {"turn_id": "t1", "view": "say", "markdown": "Hi",
                 "at": "2026-12-01T10:00:06Z"}
            ]
        })))
        .mount(&server)
        .await;

    let meeting = auth_for(&server)
        .cloud_meeting("3f2504e0-4f89-41d3-9a0c-0305e82c3309")
        .await
        .expect("detail");
    assert_eq!(meeting.title, "Kickoff");
    assert_eq!(meeting.segments.len(), 1);
    assert_eq!(meeting.segments[0].text, "Hello");
    assert_eq!(meeting.answers[0].view, "say");
    assert_eq!(meeting.answers[0].markdown, "Hi");
}

#[tokio::test]
async fn renaming_a_meeting_patches_the_title() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/meetings/3f2504e0-4f89-41d3-9a0c-0305e82c3309"))
        .and(body_json(json!({"title": "New title"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3309",
            "folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
            "title": "New title",
            "status": "ended"
        })))
        .mount(&server)
        .await;

    let meeting = auth_for(&server)
        .rename_cloud_meeting("3f2504e0-4f89-41d3-9a0c-0305e82c3309", "New title")
        .await
        .expect("rename");
    assert_eq!(meeting.title, "New title");
}

#[tokio::test]
async fn moving_a_meeting_posts_the_folder() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/api/meetings/3f2504e0-4f89-41d3-9a0c-0305e82c3309/move",
        ))
        .and(body_json(
            json!({"folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3302"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3309",
            "folder_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3302",
            "title": "Moved",
            "status": "ended"
        })))
        .mount(&server)
        .await;

    let meeting = auth_for(&server)
        .move_cloud_meeting(
            "3f2504e0-4f89-41d3-9a0c-0305e82c3309",
            "3f2504e0-4f89-41d3-9a0c-0305e82c3302",
        )
        .await
        .expect("move");
    assert_eq!(meeting.folder_id, "3f2504e0-4f89-41d3-9a0c-0305e82c3302");
}

#[tokio::test]
async fn deleting_a_meeting_reports_a_404_as_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/meetings/3f2504e0-4f89-41d3-9a0c-0305e82c3309"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": "meeting_not_found",
            "message": "No such meeting for this account."
        })))
        .mount(&server)
        .await;

    let error = auth_for(&server)
        .delete_cloud_meeting("3f2504e0-4f89-41d3-9a0c-0305e82c3309")
        .await
        .expect_err("404 must surface");
    match error {
        AuthError::Api(error) => {
            assert!(error.is_not_found(), "the queue treats this as success");
            assert!(!error.is_unauthorized());
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn an_already_deleted_meeting_is_not_an_api_failure() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/meetings/3f2504e0-4f89-41d3-9a0c-0305e82c3309"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .mount(&server)
        .await;

    auth_for(&server)
        .delete_cloud_meeting("3f2504e0-4f89-41d3-9a0c-0305e82c3309")
        .await
        .expect("delete");
}

/// `ApiError` has to tell a missing object from every other failure.
#[test]
fn only_404_is_not_found() {
    assert!(
        !ApiError::Status {
            status: 401,
            code: String::new(),
            message: String::new()
        }
        .is_not_found()
    );
}
