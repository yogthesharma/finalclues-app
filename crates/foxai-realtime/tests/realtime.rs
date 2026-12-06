//! Integration tests against a local fake fox-realtime WebSocket server.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use foxai_capture::{AudioFrame, CHANNEL_MIC, CHANNEL_SYSTEM};
use foxai_core::api::ApiClient;
use foxai_core::auth::AuthManager;
use foxai_core::token_store::MemoryTokenStore;
use foxai_realtime::{
    BackoffSchedule, FatalReason, RealtimeClient, RealtimeConfig, RealtimeEvent,
    SIGNED_OUT_CLOSE_REASON,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// -------------------------------------------------------------------------
// Fake WebSocket server
// -------------------------------------------------------------------------

#[derive(Clone)]
enum Step {
    /// Read one client frame and record it.
    Expect,
    /// Send a JSON text frame.
    Send(Value),
    /// Close the connection with a code.
    Close(u16),
    /// Close the connection with a code and a reason.
    CloseWith(u16, String),
    /// Drop the connection abruptly (a network failure).
    Drop,
}

#[derive(Clone, Debug)]
enum Received {
    Text(Value),
    Binary(Vec<u8>),
    Close(Option<u16>),
    Other,
}

struct Inner {
    plans: Mutex<VecDeque<Vec<Step>>>,
    received: Mutex<Vec<Vec<Received>>>,
    accept: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Clone)]
struct FakeServer {
    addr: SocketAddr,
    inner: Arc<Inner>,
}

impl FakeServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let inner = Arc::new(Inner {
            plans: Mutex::new(VecDeque::new()),
            received: Mutex::new(Vec::new()),
            accept: Mutex::new(None),
        });
        let accept_inner = inner.clone();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let connection_inner = accept_inner.clone();
                tokio::spawn(async move {
                    serve_connection(connection_inner, stream).await;
                });
            }
        });
        *inner.accept.lock().expect("accept lock") = Some(handle);
        Self { addr, inner }
    }

    fn url(&self) -> String {
        format!("ws://{}", self.addr)
    }

    fn plan(&self, steps: Vec<Step>) {
        self.plan_many(vec![steps]);
    }

    fn plan_many(&self, plans: Vec<Vec<Step>>) {
        let mut queue = self.inner.plans.lock().expect("plans");
        for plan in plans {
            queue.push_back(plan);
        }
    }

    fn connection_count(&self) -> usize {
        self.inner.received.lock().expect("received").len()
    }

    fn received(&self, index: usize) -> Vec<Received> {
        self.inner
            .received
            .lock()
            .expect("received")
            .get(index)
            .cloned()
            .unwrap_or_default()
    }

    async fn wait_for_connections(&self, count: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while self.connection_count() < count {
            if tokio::time::Instant::now() >= deadline {
                panic!("only {} connections arrived", self.connection_count());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        if let Some(handle) = self.inner.accept.lock().expect("accept lock").take() {
            handle.abort();
        }
    }
}

async fn serve_connection(inner: Arc<Inner>, stream: TcpStream) {
    let Ok(mut ws) = accept_async(stream).await else {
        return;
    };
    let index = {
        let mut received = inner.received.lock().expect("received");
        let index = received.len();
        received.push(Vec::new());
        index
    };

    let plan = inner
        .plans
        .lock()
        .expect("plans")
        .pop_front()
        .unwrap_or_default();
    for step in plan {
        match step {
            Step::Expect => match ws.next().await {
                Some(Ok(message)) => record(&inner, index, message),
                _ => return,
            },
            Step::Send(value) => {
                if ws
                    .send(Message::Text(value.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Step::Close(code) => {
                let _ = ws
                    .close(Some(CloseFrame {
                        code: CloseCode::from(code),
                        reason: "".into(),
                    }))
                    .await;
                return;
            }
            Step::CloseWith(code, reason) => {
                let _ = ws
                    .close(Some(CloseFrame {
                        code: CloseCode::from(code),
                        reason: reason.into(),
                    }))
                    .await;
                return;
            }
            Step::Drop => return,
        }
    }

    while let Some(Ok(message)) = ws.next().await {
        record(&inner, index, message);
    }
}

fn record(inner: &Inner, index: usize, message: Message) {
    let received = match message {
        Message::Text(text) => match serde_json::from_str::<Value>(text.as_str()) {
            Ok(value) => Received::Text(value),
            Err(_) => Received::Other,
        },
        Message::Binary(bytes) => Received::Binary(bytes.to_vec()),
        Message::Close(frame) => Received::Close(frame.map(|frame| u16::from(frame.code))),
        _ => Received::Other,
    };
    inner.received.lock().expect("received")[index].push(received);
}

fn texts_of(received: &[Received], kind: &str) -> Vec<Value> {
    received
        .iter()
        .filter_map(|item| match item {
            Received::Text(value) if value.get("type").and_then(Value::as_str) == Some(kind) => {
                Some(value.clone())
            }
            _ => None,
        })
        .collect()
}

fn binaries_of(received: &[Received]) -> Vec<Vec<u8>> {
    received
        .iter()
        .filter_map(|item| match item {
            Received::Binary(bytes) => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}

fn text_types(received: &[Received]) -> Vec<String> {
    received
        .iter()
        .filter_map(|item| match item {
            Received::Text(value) => value.get("type").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        })
        .collect()
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64
}

fn hello_ok(session: &str, resumed: bool, mins: i64, expires: i64) -> Value {
    json!({
        "type": "hello.ok",
        "session_id": session,
        "resumed": resumed,
        "server_version": "0.1.0",
        "mins_left": mins,
        "token_expires_at": expires,
    })
}

fn auth_with_token(api_url: &str, token: &str) -> Arc<AuthManager> {
    let store = Arc::new(MemoryTokenStore::with_token("frt_initial"));
    let auth = AuthManager::new(ApiClient::new(api_url), store);
    auth.set_access_token(token, 3600);
    Arc::new(auth)
}

fn fast_backoff(millis: u64) -> BackoffSchedule {
    BackoffSchedule::new(
        vec![Duration::from_millis(millis)],
        Duration::from_millis(millis),
    )
}

async fn wait_event<F>(
    receiver: &mut broadcast::Receiver<RealtimeEvent>,
    predicate: F,
    duration: Duration,
) -> RealtimeEvent
where
    F: Fn(&RealtimeEvent) -> bool,
{
    let deadline = tokio::time::Instant::now() + duration;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            panic!("timed out waiting for an event");
        }
        match tokio::time::timeout(remaining, receiver.recv()).await {
            Ok(Ok(event)) if predicate(&event) => return event,
            Ok(Ok(_)) => {}
            Ok(Err(err)) => panic!("event stream error: {err}"),
            Err(_) => panic!("timed out waiting for an event"),
        }
    }
}

async fn wait_for<F>(mut predicate: F, duration: Duration)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + duration;
    while !predicate() {
        if tokio::time::Instant::now() >= deadline {
            panic!("condition not met before the deadline");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[tokio::test]
async fn handshake_success_emits_connected() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 512, now_secs() + 3600)),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    let mut events = handle.events();

    let event = wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;
    match event {
        RealtimeEvent::Connected {
            session_id,
            resumed,
            mins_left,
        } => {
            assert_eq!(session_id, "s_1");
            assert!(!resumed);
            assert_eq!(mins_left, 512);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    wait_for(|| server.connection_count() == 1, Duration::from_secs(2)).await;
    let hello = texts_of(&server.received(0), "hello");
    assert_eq!(hello.len(), 1);
    assert_eq!(hello[0]["token"], "access_1");
    assert_eq!(hello[0]["resume"], Value::Null);
    assert!(
        hello[0]["client"]
            .as_str()
            .expect("client")
            .starts_with("fox-app/")
    );
    assert!(hello[0]["platform"].is_string());
}

#[tokio::test]
async fn hello_error_notice_is_fatal_and_does_not_reconnect() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(json!({
            "type": "hello.error",
            "code": "notice",
            "message": "accept version 2"
        })),
        Step::Close(4403),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    let mut events = handle.events();

    let event = wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Fatal(_)),
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(
        event,
        RealtimeEvent::Fatal(FatalReason::Notice { .. })
    ));

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.connection_count(), 1, "no reconnect after 4403");
}

#[tokio::test]
async fn a_drop_reconnects_with_the_session_id() {
    let server = FakeServer::start().await;
    server.plan_many(vec![
        vec![
            Step::Expect,
            Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
            Step::Drop,
        ],
        vec![
            Step::Expect,
            Step::Send(hello_ok("s_1", true, 100, now_secs() + 3600)),
        ],
    ]);
    let config = RealtimeConfig {
        backoff: fast_backoff(50),
        ..RealtimeConfig::new(server.url())
    };
    let handle =
        RealtimeClient::connect(config, auth_with_token("http://unused.invalid", "access_1"));
    let mut events = handle.events();

    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { resumed: false, .. }),
        Duration::from_secs(3),
    )
    .await;
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { resumed: true, .. }),
        Duration::from_secs(3),
    )
    .await;

    server.wait_for_connections(2).await;
    let second = texts_of(&server.received(1), "hello");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0]["resume"], "s_1");
}

#[tokio::test]
async fn close_4401_refreshes_the_token_once_then_reconnects() {
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access_new",
            "expires_in": 3600,
            "refresh_token": "frt_new"
        })))
        .mount(&api)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(api.uri()), store.clone());
    auth.set_access_token("access_old", 3600);
    let auth = Arc::new(auth);

    let server = FakeServer::start().await;
    server.plan_many(vec![
        vec![
            Step::Expect,
            Step::Send(json!({
                "type": "hello.error",
                "code": "auth",
                "message": "token expired"
            })),
            Step::Close(4401),
        ],
        vec![
            Step::Expect,
            Step::Send(hello_ok("s_2", false, 100, now_secs() + 3600)),
        ],
    ]);
    let config = RealtimeConfig {
        backoff: fast_backoff(50),
        ..RealtimeConfig::new(server.url())
    };
    let handle = RealtimeClient::connect(config, auth);
    let mut events = handle.events();

    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    server.wait_for_connections(2).await;
    let refresh_requests = api
        .received_requests()
        .await
        .expect("requests")
        .into_iter()
        .filter(|request| request.url.path() == "/api/token/refresh")
        .count();
    assert_eq!(refresh_requests, 1, "exactly one refresh");
    assert_eq!(store.token().as_deref(), Some("frt_new"));
    let second = texts_of(&server.received(1), "hello");
    assert_eq!(second[0]["token"], "access_new");
}

#[tokio::test]
async fn close_4401_signed_out_is_fatal_and_does_not_refresh() {
    // A refresh endpoint that would succeed if the client (wrongly) refreshed.
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access_new",
            "expires_in": 3600,
            "refresh_token": "frt_new"
        })))
        .mount(&api)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(api.uri()), store.clone());
    auth.set_access_token("access_old", 3600);

    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
        Step::CloseWith(4401, SIGNED_OUT_CLOSE_REASON.to_owned()),
    ]);
    let handle = RealtimeClient::connect(RealtimeConfig::new(server.url()), Arc::new(auth));
    let mut events = handle.events();

    let event = wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Fatal(_)),
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(event, RealtimeEvent::Fatal(FatalReason::Revoked)));

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        server.connection_count(),
        1,
        "no reconnect after a revoked 4401"
    );
    let refreshes = api
        .received_requests()
        .await
        .expect("requests")
        .into_iter()
        .filter(|request| request.url.path() == "/api/token/refresh")
        .count();
    assert_eq!(refreshes, 0, "a revoked device must not be refreshed (C3)");
    // Deleting the token is the app's job (C8 §6); the client only reports it.
    assert_eq!(store.token().as_deref(), Some("frt_old"));
}

#[tokio::test]
async fn close_4409_is_fatal_replaced() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
        Step::Close(4409),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    let mut events = handle.events();

    let event = wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Fatal(_)),
        Duration::from_secs(3),
    )
    .await;
    assert!(matches!(event, RealtimeEvent::Fatal(FatalReason::Replaced)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.connection_count(), 1, "no reconnect after 4409");
}

#[tokio::test]
async fn audio_frames_have_the_c3_layout_and_sequences_reset() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    handle.send_json(json!({"type": "voice.start"}));
    handle.send_audio(AudioFrame {
        channel: CHANNEL_SYSTEM,
        pcm: [0xAA; 1024],
    });
    handle.send_audio(AudioFrame {
        channel: CHANNEL_MIC,
        pcm: [0xBB; 1024],
    });
    // A new voice.start resets the per-channel sequences.
    handle.send_json(json!({"type": "voice.start"}));
    handle.send_audio(AudioFrame {
        channel: CHANNEL_SYSTEM,
        pcm: [0xCC; 1024],
    });

    wait_for(
        || binaries_of(&server.received(0)).len() >= 3,
        Duration::from_secs(3),
    )
    .await;
    let frames = binaries_of(&server.received(0));
    assert_eq!(frames.len(), 3);
    for frame in &frames {
        assert_eq!(frame.len(), 1029);
    }

    assert_eq!(frames[0][0], CHANNEL_SYSTEM);
    assert_eq!(&frames[0][1..5], &[0, 0, 0, 0]);
    assert_eq!(&frames[0][5..], &[0xAA; 1024]);

    assert_eq!(frames[1][0], CHANNEL_MIC);
    assert_eq!(&frames[1][1..5], &[0, 0, 0, 0]);
    assert_eq!(&frames[1][5..], &[0xBB; 1024]);

    assert_eq!(frames[2][0], CHANNEL_SYSTEM);
    assert_eq!(
        &frames[2][1..5],
        &[0, 0, 0, 0],
        "sequence reset by voice.start"
    );
    assert_eq!(&frames[2][5..], &[0xCC; 1024]);

    let types = text_types(&server.received(0));
    assert_eq!(types.iter().filter(|t| *t == "voice.start").count(), 2);
}

#[tokio::test]
async fn audio_is_buffered_and_replayed_after_a_resumed_reconnect() {
    let server = FakeServer::start().await;
    server.plan_many(vec![
        vec![
            Step::Expect, // hello
            Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
            Step::Expect, // voice.start
            Step::Expect, // one audio frame
            Step::Drop,
        ],
        vec![
            Step::Expect, // hello with resume
            Step::Send(hello_ok("s_1", true, 100, now_secs() + 3600)),
            Step::Expect, // fresh voice.start
            Step::Expect, // replayed audio frame 1
            Step::Expect, // replayed audio frame 2
        ],
    ]);
    let config = RealtimeConfig {
        backoff: fast_backoff(300),
        ..RealtimeConfig::new(server.url())
    };
    let handle =
        RealtimeClient::connect(config, auth_with_token("http://unused.invalid", "access_1"));
    let mut events = handle.events();

    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { resumed: false, .. }),
        Duration::from_secs(3),
    )
    .await;

    handle.send_json(json!({"type": "voice.start"}));
    handle.send_audio(AudioFrame {
        channel: CHANNEL_SYSTEM,
        pcm: [0x11; 1024],
    });

    wait_for(
        || !binaries_of(&server.received(0)).is_empty(),
        Duration::from_secs(3),
    )
    .await;

    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Disconnected { .. }),
        Duration::from_secs(3),
    )
    .await;

    // Buffered while disconnected.
    handle.send_audio(AudioFrame {
        channel: CHANNEL_SYSTEM,
        pcm: [0x22; 1024],
    });
    handle.send_audio(AudioFrame {
        channel: CHANNEL_SYSTEM,
        pcm: [0x33; 1024],
    });

    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { resumed: true, .. }),
        Duration::from_secs(3),
    )
    .await;

    server.wait_for_connections(2).await;
    wait_for(
        || binaries_of(&server.received(1)).len() >= 2,
        Duration::from_secs(3),
    )
    .await;

    let second = server.received(1);
    let starts = texts_of(&second, "voice.start");
    assert_eq!(starts.len(), 1, "a fresh voice.start is sent before replay");
    let frames = binaries_of(&second);
    assert_eq!(frames.len(), 2);
    assert_eq!(&frames[0][1..5], &[0, 0, 0, 0]);
    assert_eq!(&frames[0][5..], &[0x22; 1024]);
    assert_eq!(&frames[1][1..5], &[0, 0, 0, 1]);
    assert_eq!(&frames[1][5..], &[0x33; 1024]);
}

#[tokio::test]
async fn sticky_frames_are_resent_after_a_non_resumed_session() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
        Step::Expect,
        Step::Expect,
        Step::Expect,
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    handle.set_sticky_config(Some(json!({
        "type": "config.update",
        "reasoning": true
    })));
    handle.set_sticky_profile(json!({
        "type": "profile.set",
        "id": "r1",
        "kind": "resume",
        "filename": "resume.pdf",
        "mime_type": "application/pdf",
        "data_b64": "AA=="
    }));
    handle.set_sticky_workspace(Some(json!({
        "type": "workspace.sync",
        "id": "w1",
        "full": true,
        "upsert": [],
        "delete": []
    })));

    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    wait_for(
        || text_types(&server.received(0)).len() >= 4,
        Duration::from_secs(3),
    )
    .await;
    let types = text_types(&server.received(0));
    assert_eq!(
        types,
        vec!["hello", "config.update", "profile.set", "workspace.sync"]
    );
}

#[tokio::test]
async fn clear_sticky_profile_and_workspace_are_not_resent() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    handle.set_sticky_config(Some(json!({"type": "config.update"})));
    handle.set_sticky_profile(json!({
        "type": "profile.set",
        "id": "r1",
        "kind": "resume"
    }));
    handle.set_sticky_workspace(Some(json!({"type": "workspace.sync", "full": true})));
    handle.clear_sticky_profile("resume");
    handle.clear_sticky_workspace();

    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    wait_for(
        || text_types(&server.received(0)).len() >= 2,
        Duration::from_secs(3),
    )
    .await;
    // Only the config is left to re-send; the cleared profile and workspace
    // must not appear.
    assert_eq!(
        text_types(&server.received(0)),
        vec!["hello", "config.update"]
    );
}

#[tokio::test]
async fn profile_clear_and_workspace_clear_frames_update_sticky() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    handle.set_sticky_config(Some(json!({"type": "config.update"})));
    handle.set_sticky_profile(json!({
        "type": "profile.set",
        "id": "r1",
        "kind": "resume"
    }));
    handle.set_sticky_workspace(Some(json!({"type": "workspace.sync", "full": true})));
    // Sent before connecting, so the sticky state must already be cleared when
    // the new session re-sends its setup.
    handle.send_json(json!({"type": "profile.clear", "id": "r1", "kind": "resume"}));
    handle.send_json(json!({"type": "workspace.clear"}));

    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    wait_for(
        || text_types(&server.received(0)).len() >= 4,
        Duration::from_secs(3),
    )
    .await;
    let types = text_types(&server.received(0));
    assert!(types.contains(&"config.update".to_owned()));
    assert!(!types.contains(&"profile.set".to_owned()));
    assert!(!types.contains(&"workspace.sync".to_owned()));
    // The clear frames themselves are forwarded to the server.
    assert!(types.contains(&"profile.clear".to_owned()));
    assert!(types.contains(&"workspace.clear".to_owned()));
}

#[tokio::test]
async fn auth_refresh_carries_a_fresh_token_before_a_short_expiry() {
    // The proactive refresh must call the API, not reuse the cached token.
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/token/refresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access_fresh",
            "expires_in": 3600,
            "refresh_token": "frt_new"
        })))
        .mount(&api)
        .await;

    let store = Arc::new(MemoryTokenStore::with_token("frt_old"));
    let auth = AuthManager::new(ApiClient::new(api.uri()), store.clone());
    // The cached token is still valid, but the scheduled refresh must not use
    // it: `access_live` must never appear in an `auth.refresh`.
    auth.set_access_token("access_live", 3600);
    let auth = Arc::new(auth);

    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs())),
        Step::Expect,
    ]);
    let handle = RealtimeClient::connect(RealtimeConfig::new(server.url()), auth);
    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    // The refresh is deliberately floored at 5 s, so allow headroom.
    wait_for(
        || !texts_of(&server.received(0), "auth.refresh").is_empty(),
        Duration::from_secs(10),
    )
    .await;
    let refresh = texts_of(&server.received(0), "auth.refresh");
    assert_eq!(refresh[0]["token"], "access_fresh");
    assert_eq!(store.token().as_deref(), Some("frt_new"));
}

#[tokio::test]
async fn close_sends_a_normal_close() {
    let server = FakeServer::start().await;
    server.plan(vec![
        Step::Expect,
        Step::Send(hello_ok("s_1", false, 100, now_secs() + 3600)),
    ]);
    let handle = RealtimeClient::connect(
        RealtimeConfig::new(server.url()),
        auth_with_token("http://unused.invalid", "access_1"),
    );
    let mut events = handle.events();
    wait_event(
        &mut events,
        |e| matches!(e, RealtimeEvent::Connected { .. }),
        Duration::from_secs(3),
    )
    .await;

    handle.close();
    wait_for(
        || {
            server
                .received(0)
                .iter()
                .any(|item| matches!(item, Received::Close(code) if code.is_none() || *code == Some(1000)))
        },
        Duration::from_secs(3),
    )
    .await;

    // The task stops; no fatal event is emitted.
    let result = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            match events.recv().await {
                Ok(RealtimeEvent::Fatal(reason)) => panic!("unexpected fatal: {reason:?}"),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    })
    .await;
    let _ = result;
}
