//! The fox-realtime connection state machine (C3).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as StdInstant, SystemTime, UNIX_EPOCH};

use foxai_capture::{AudioFrame, CHANNEL_MIC};
use foxai_core::auth::AuthManager;
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

/// Bytes in one C3 audio frame: 1 channel + 4 sequence + 1024 PCM = 1029.
pub const FRAME_BYTES: usize = 1029;
/// The client treats 45 s without any frame as a dead connection (C3).
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// Refresh the access token this long before it expires (C1/C3).
pub const REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);
/// Earliest an `auth.refresh` is scheduled, to avoid a reconnect stampede.
const MIN_REFRESH_DELAY: Duration = Duration::from_secs(5);
/// Latest an `auth.refresh` is scheduled; access tokens live one hour (C1).
const MAX_REFRESH_DELAY: Duration = Duration::from_secs(3600);
/// How long an audio frame is kept for replay after a disconnect.
pub const RING_DURATION: Duration = Duration::from_secs(10);

const EVENT_BUFFER: usize = 256;
const USER_CHANNEL: u8 = 0;
const MIC_CHANNEL: u8 = CHANNEL_MIC;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = SplitSink<Ws, Message>;

/// Exponential-ish reconnect backoff: 0.5 s, 1 s, 2 s, 4 s, then 5 s (C3).
#[derive(Debug, Clone)]
pub struct BackoffSchedule {
    delays: Vec<Duration>,
    steady: Duration,
}

impl Default for BackoffSchedule {
    fn default() -> Self {
        Self {
            delays: vec![
                Duration::from_millis(500),
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
            ],
            steady: Duration::from_secs(5),
        }
    }
}

impl BackoffSchedule {
    /// Build a schedule from an explicit list and a steady-state delay.
    pub fn new(delays: Vec<Duration>, steady: Duration) -> Self {
        Self { delays, steady }
    }

    /// The delay for reconnect attempt `attempt` (zero-based).
    pub fn delay(&self, attempt: usize) -> Duration {
        self.delays.get(attempt).copied().unwrap_or(self.steady)
    }
}

/// Connection settings for [`RealtimeClient::connect`].
#[derive(Debug, Clone)]
pub struct RealtimeConfig {
    /// WebSocket URL, from `account.realtime_url`.
    pub url: String,
    /// Client string, `fox-app/<version>`.
    pub client: String,
    /// Platform string, for example `macos-arm64`.
    pub platform: String,
    /// Reconnect backoff.
    pub backoff: BackoffSchedule,
    /// Idle timeout; reset on every received frame.
    pub idle_timeout: Duration,
    /// How long to wait for `hello.ok` after sending `hello`.
    pub handshake_timeout: Duration,
    /// How long to wait for the TCP/TLS/WebSocket connect.
    pub connect_timeout: Duration,
    /// Whether the server may send PostHog events for this session (C3/C11).
    /// `false` is sent to the server as `"analytics": false`.
    pub analytics: bool,
    /// Client capabilities announced in `hello` (C13 `board`, C15
    /// `panel_history`). A server that does not know a feature ignores it.
    pub features: Vec<String>,
}

impl RealtimeConfig {
    /// Build a config for `url` with the standard client and platform strings.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            client: foxai_core::platform::client_string(),
            platform: foxai_core::platform::platform().to_owned(),
            backoff: BackoffSchedule::default(),
            idle_timeout: IDLE_TIMEOUT,
            handshake_timeout: Duration::from_secs(15),
            connect_timeout: Duration::from_secs(10),
            analytics: true,
            features: vec!["board".to_owned(), "panel_history".to_owned()],
        }
    }
}

/// The C3 `hello` frame. `"analytics": false` tells fox-realtime not to send
/// PostHog events for the session (C11 §3); absent/true is the default.
/// `features` (C13) lists the client capabilities; an older server ignores it.
fn hello_frame(config: &RealtimeConfig, token: &str, resume: &Option<String>) -> Value {
    json!({
        "type": "hello",
        "token": token,
        "client": config.client,
        "platform": config.platform,
        "resume": resume,
        "analytics": config.analytics,
        "features": config.features,
    })
}

/// The exact close reason fox-realtime uses when a device was revoked
/// (C8 §4). Such a `4401` must clear the tokens instead of refreshing them.
pub const SIGNED_OUT_CLOSE_REASON: &str = "This device was signed out.";

/// Why the client stopped for good.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FatalReason {
    /// No usable login; the user must run `finalclues login`.
    NeedsLogin,
    /// The device (or its user) was signed out elsewhere; fox-realtime closed
    /// the session with `4401` and C3 says not to refresh (C8 §4).
    Revoked,
    /// Another connection for this device replaced this one (4409).
    Replaced,
    /// The client is too old (4426); the server's minimum version is included.
    UpgradeRequired {
        /// Minimum client version accepted by the server.
        minimum: String,
    },
    /// The privacy notice must be accepted (4403).
    Notice {
        /// Server message.
        message: String,
    },
    /// The account has no voice minutes left (C1 `plan` is `none`, 4403).
    Plan {
        /// Server message.
        message: String,
    },
    /// The prepaid voice-minute balance is exhausted (4403).
    Limit {
        /// Server message.
        message: String,
    },
    /// An unrecoverable protocol error.
    Protocol {
        /// Server message.
        message: String,
    },
}

/// Events emitted by the connection task.
#[derive(Debug, Clone)]
pub enum RealtimeEvent {
    /// A `hello.ok` completed. `resumed` is true when the server kept the
    /// previous session.
    Connected {
        /// Server session id.
        session_id: String,
        /// Whether the previous session was resumed.
        resumed: bool,
        /// Voice minutes left.
        mins_left: i64,
    },
    /// A JSON frame from the server.
    Frame(Value),
    /// The connection dropped.
    Disconnected {
        /// WebSocket close code, when the peer sent one.
        code: Option<u16>,
        /// Human-readable reason.
        reason: String,
        /// Whether the client will retry.
        will_retry: bool,
    },
    /// The client stopped and will not reconnect.
    Fatal(FatalReason),
}

/// A handle to a running realtime connection.
#[derive(Clone)]
pub struct RealtimeHandle {
    commands: mpsc::UnboundedSender<Command>,
    events: broadcast::Sender<RealtimeEvent>,
    initial_events: Arc<Mutex<Option<broadcast::Receiver<RealtimeEvent>>>>,
    sticky: Arc<Mutex<Sticky>>,
}

impl RealtimeHandle {
    /// Queue a JSON frame to send. Frames sent while disconnected are dropped
    /// (except `voice.start` / `dictation.start`, which update the replay
    /// state), matching C3.
    ///
    /// `profile.clear` and `workspace.clear` also update the sticky state
    /// synchronously, so cleared data is not re-sent after a new session.
    pub fn send_json(&self, frame: Value) {
        match frame.get("type").and_then(Value::as_str) {
            Some("profile.clear") => {
                if let Ok(mut sticky) = self.sticky.lock() {
                    sticky.clear_profile_from(&frame);
                }
            }
            Some("workspace.clear") => {
                if let Ok(mut sticky) = self.sticky.lock() {
                    sticky.workspace = None;
                }
            }
            _ => {}
        }
        let _ = self.commands.send(Command::Json(frame));
    }

    /// Queue one audio frame. It is turned into a 1029-byte binary frame with
    /// the per-channel sequence number.
    pub fn send_audio(&self, frame: AudioFrame) {
        let _ = self.commands.send(Command::Audio(Box::new(frame)));
    }

    /// Set the sticky `config.update` frame re-sent after a non-resumed
    /// reconnect. `None` clears it.
    pub fn set_sticky_config(&self, frame: Option<Value>) {
        if let Ok(mut sticky) = self.sticky.lock() {
            sticky.config = frame;
        }
    }

    /// Set a sticky `profile.set` frame (keyed by `id` and `kind`).
    pub fn set_sticky_profile(&self, frame: Value) {
        if let Ok(mut sticky) = self.sticky.lock() {
            sticky.set_profile(frame);
        }
    }

    /// Set the sticky full `workspace.sync` frame. `None` clears it.
    pub fn set_sticky_workspace(&self, frame: Option<Value>) {
        if let Ok(mut sticky) = self.sticky.lock() {
            sticky.workspace = frame;
        }
    }

    /// Forget every sticky `profile.set` frame of `kind` (`resume` or
    /// `profile`), so it is not re-sent after a resume.
    pub fn clear_sticky_profile(&self, kind: &str) {
        if let Ok(mut sticky) = self.sticky.lock() {
            sticky.clear_profile_kind(kind);
        }
    }

    /// Forget the sticky `workspace.sync` frame, so it is not re-sent after a
    /// resume.
    pub fn clear_sticky_workspace(&self) {
        if let Ok(mut sticky) = self.sticky.lock() {
            sticky.workspace = None;
        }
    }

    /// Subscribe to connection events. The first call returns the receiver
    /// created with the connection, so no early events are missed.
    pub fn events(&self) -> broadcast::Receiver<RealtimeEvent> {
        if let Ok(mut initial) = self.initial_events.lock()
            && let Some(receiver) = initial.take()
        {
            return receiver;
        }
        self.events.subscribe()
    }

    /// Stop the connection.
    pub fn close(&self) {
        let _ = self.commands.send(Command::Close);
    }
}

impl std::fmt::Debug for RealtimeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RealtimeHandle").finish_non_exhaustive()
    }
}

/// Entry point for the realtime client.
pub struct RealtimeClient;

impl RealtimeClient {
    /// Start the connection task and return a handle immediately.
    pub fn connect(config: RealtimeConfig, auth: Arc<AuthManager>) -> RealtimeHandle {
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let (events, initial) = {
            let (sender, receiver) = broadcast::channel(EVENT_BUFFER);
            (sender, receiver)
        };
        let sticky = Arc::new(Mutex::new(Sticky::default()));
        let handle = RealtimeHandle {
            commands: commands.clone(),
            events: events.clone(),
            initial_events: Arc::new(Mutex::new(Some(initial))),
            sticky: sticky.clone(),
        };
        let connection = Connection::new(config, auth, commands_rx, events, sticky);
        tokio::spawn(connection.run());
        handle
    }
}

enum Command {
    Json(Value),
    /// Boxed because an [`AudioFrame`] is 1 KiB.
    Audio(Box<AudioFrame>),
    Close,
}

#[derive(Default, Clone)]
struct Sticky {
    config: Option<Value>,
    profiles: Vec<Value>,
    workspace: Option<Value>,
}

impl Sticky {
    fn set_profile(&mut self, frame: Value) {
        let kind = frame
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = frame.get("id").and_then(Value::as_str).unwrap_or_default();
        if let Some(slot) = self.profiles.iter_mut().find(|existing| {
            existing
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                == kind
                && existing
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    == id
        }) {
            *slot = frame;
        } else {
            self.profiles.push(frame);
        }
    }

    /// Drop every sticky profile of `kind`.
    fn clear_profile_kind(&mut self, kind: &str) {
        self.profiles.retain(|profile| {
            profile
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                != kind
        });
    }

    /// Apply a `profile.clear` frame: remove the exact `id`/`kind`, or every
    /// profile of `kind` when the frame has no `id`.
    fn clear_profile_from(&mut self, frame: &Value) {
        let kind = frame
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = frame.get("id").and_then(Value::as_str);
        self.profiles.retain(|profile| {
            let profile_kind = profile
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if profile_kind != kind {
                return true;
            }
            match id {
                Some(id) => {
                    profile
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        != id
                }
                None => false,
            }
        });
    }
}

struct Buffered {
    channel: u8,
    pcm: [u8; 1024],
    at: StdInstant,
}

struct SessionInfo {
    session_id: String,
    resumed: bool,
    mins_left: i64,
    token_expires_at: i64,
}

enum Outcome {
    Reconnect {
        code: Option<u16>,
        reason: String,
        resume: bool,
    },
    RefreshAuth {
        code: Option<u16>,
        reason: String,
    },
    Fatal(FatalReason),
    Stop {
        code: Option<u16>,
        reason: String,
    },
}

enum Handshake {
    /// Boxed because a live WebSocket is large.
    Connected(Box<Ws>, SessionInfo),
    Failed(Outcome),
}

struct Connection {
    config: RealtimeConfig,
    auth: Arc<AuthManager>,
    commands: mpsc::UnboundedReceiver<Command>,
    events: broadcast::Sender<RealtimeEvent>,
    sticky: Arc<Mutex<Sticky>>,
    seq: [u32; 2],
    voice_active: bool,
    dictation_active: bool,
    last_voice_start: Option<Value>,
    last_dictation_start: Option<Value>,
    ring: VecDeque<Buffered>,
    resume: Option<String>,
    auth_refreshed: bool,
    closed: bool,
}

impl Connection {
    fn new(
        config: RealtimeConfig,
        auth: Arc<AuthManager>,
        commands: mpsc::UnboundedReceiver<Command>,
        events: broadcast::Sender<RealtimeEvent>,
        sticky: Arc<Mutex<Sticky>>,
    ) -> Self {
        Self {
            config,
            auth,
            commands,
            events,
            sticky,
            seq: [0, 0],
            voice_active: false,
            dictation_active: false,
            last_voice_start: None,
            last_dictation_start: None,
            ring: VecDeque::new(),
            resume: None,
            auth_refreshed: false,
            closed: false,
        }
    }

    async fn run(mut self) {
        let mut attempt = 0usize;
        loop {
            if self.closed {
                break;
            }

            let ws = match self.connect().await {
                Ok(ws) => ws,
                Err(reason) => {
                    self.emit(RealtimeEvent::Disconnected {
                        code: None,
                        reason,
                        will_retry: true,
                    });
                    if !self.backoff(&mut attempt).await {
                        break;
                    }
                    continue;
                }
            };

            match self.handshake(ws).await {
                Handshake::Connected(ws, info) => {
                    attempt = 0;
                    self.auth_refreshed = false;
                    self.resume = Some(info.session_id.clone());
                    self.emit(RealtimeEvent::Connected {
                        session_id: info.session_id.clone(),
                        resumed: info.resumed,
                        mins_left: info.mins_left,
                    });
                    let outcome = self.session_loop(*ws, info).await;
                    if !self.apply_outcome(outcome, &mut attempt).await {
                        break;
                    }
                }
                Handshake::Failed(outcome) => {
                    if !self.apply_outcome(outcome, &mut attempt).await {
                        break;
                    }
                }
            }
        }
    }

    async fn connect(&self) -> Result<Ws, String> {
        let result = tokio::time::timeout(
            self.config.connect_timeout,
            tokio_tungstenite::connect_async(&self.config.url),
        )
        .await;
        match result {
            Ok(Ok((ws, _response))) => Ok(ws),
            Ok(Err(err)) => Err(err.to_string()),
            Err(_) => Err("connect timed out".to_owned()),
        }
    }

    async fn handshake(&mut self, mut ws: Ws) -> Handshake {
        let token = match self.auth.access_token().await {
            Ok(token) => token,
            Err(_) => return Handshake::Failed(Outcome::Fatal(FatalReason::NeedsLogin)),
        };
        let hello = hello_frame(&self.config, &token, &self.resume);
        if let Err(reason) = send_text_ws(&mut ws, &hello).await {
            return Handshake::Failed(Outcome::Reconnect {
                code: None,
                reason,
                resume: true,
            });
        }

        let deadline = Instant::now() + self.config.handshake_timeout;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    return Handshake::Failed(Outcome::Reconnect {
                        code: None,
                        reason: "handshake timed out".to_owned(),
                        resume: true,
                    });
                }
                message = ws.next() => {
                    match message {
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
                                match value.get("type").and_then(Value::as_str) {
                                    Some("hello.ok") => {
                                        let info = SessionInfo {
                                            session_id: value
                                                .get("session_id")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default()
                                                .to_owned(),
                                            resumed: value
                                                .get("resumed")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false),
                                            mins_left: value
                                                .get("mins_left")
                                                .and_then(Value::as_i64)
                                                .unwrap_or(0),
                                            token_expires_at: value
                                                .get("token_expires_at")
                                                .and_then(Value::as_i64)
                                                .unwrap_or(0),
                                        };
                                        return Handshake::Connected(Box::new(ws), info);
                                    }
                                    Some("hello.error") => {
                                        let code = value.get("code").and_then(Value::as_str).unwrap_or("");
                                        let message =
                                            value.get("message").and_then(Value::as_str).unwrap_or("");
                                        return Handshake::Failed(error_outcome(code, message));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            return Handshake::Failed(close_outcome(
                                frame.as_ref().map(|f| u16::from(f.code)),
                                frame.map(|f| f.reason.to_string()).unwrap_or_default(),
                            ));
                        }
                        Some(Ok(_)) => {}
                        Some(Err(err)) => {
                            return Handshake::Failed(Outcome::Reconnect {
                                code: None,
                                reason: err.to_string(),
                                resume: true,
                            });
                        }
                        None => {
                            return Handshake::Failed(Outcome::Reconnect {
                                code: None,
                                reason: "connection closed during handshake".to_owned(),
                                resume: true,
                            });
                        }
                    }
                }
            }
        }
    }

    async fn session_loop(&mut self, ws: Ws, info: SessionInfo) -> Outcome {
        let (mut sink, mut stream) = ws.split();

        if info.resumed {
            if let Err(reason) = self.replay(&mut sink).await {
                return Outcome::Reconnect {
                    code: None,
                    reason,
                    resume: true,
                };
            }
        } else {
            // A new session has no server-side state to catch up with, so
            // buffered audio from the last disconnect is discarded.
            self.ring.clear();
            if let Err(reason) = self.send_sticky(&mut sink).await {
                return Outcome::Reconnect {
                    code: None,
                    reason,
                    resume: true,
                };
            }
        }

        let mut last_activity = Instant::now();
        let mut next_refresh = schedule_from_now(refresh_delay(info.token_expires_at));
        let idle_timeout = self.config.idle_timeout;

        loop {
            let idle_deadline = last_activity + idle_timeout;
            let refresh_deadline = next_refresh;
            tokio::select! {
                command = self.commands.recv() => {
                    match command {
                        Some(Command::Close) => {
                            self.closed = true;
                            let _ = sink.close().await;
                            return Outcome::Stop {
                                code: None,
                                reason: "closed by the app".to_owned(),
                            };
                        }
                        Some(command) => {
                            if let Some(outcome) = self.handle_command(command, &mut sink).await {
                                return outcome;
                            }
                        }
                        None => {
                            return Outcome::Stop {
                                code: None,
                                reason: "handle dropped".to_owned(),
                            };
                        }
                    }
                }
                message = stream.next() => {
                    last_activity = Instant::now();
                    match message {
                        Some(Ok(message)) => {
                            if let Some(outcome) = self.handle_message(message, &mut next_refresh) {
                                return outcome;
                            }
                        }
                        Some(Err(err)) => {
                            return Outcome::Reconnect {
                                code: None,
                                reason: err.to_string(),
                                resume: true,
                            };
                        }
                        None => {
                            return Outcome::Reconnect {
                                code: None,
                                reason: "connection closed by peer".to_owned(),
                                resume: true,
                            };
                        }
                    }
                }
                _ = tokio::time::sleep_until(idle_deadline) => {
                    return Outcome::Reconnect {
                        code: None,
                        reason: "idle timeout".to_owned(),
                        resume: true,
                    };
                }
                _ = tokio::time::sleep_until(refresh_deadline) => {
                    self.send_auth_refresh(&mut sink).await;
                    next_refresh = far_future_instant();
                }
            }
        }
    }

    fn handle_message(&mut self, message: Message, next_refresh: &mut Instant) -> Option<Outcome> {
        match message {
            Message::Text(text) => {
                let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                    return None;
                };
                match value.get("type").and_then(Value::as_str) {
                    Some("hello.error") => {
                        let code = value.get("code").and_then(Value::as_str).unwrap_or("");
                        let message = value.get("message").and_then(Value::as_str).unwrap_or("");
                        return Some(error_outcome(code, message));
                    }
                    Some("auth.ok") => {
                        if let Some(expires) = value.get("token_expires_at").and_then(Value::as_i64)
                        {
                            *next_refresh = schedule_from_now(refresh_delay(expires));
                        }
                    }
                    _ => {}
                }
                self.emit(RealtimeEvent::Frame(value));
            }
            Message::Close(frame) => {
                return Some(close_outcome(
                    frame.as_ref().map(|f| u16::from(f.code)),
                    frame.map(|f| f.reason.to_string()).unwrap_or_default(),
                ));
            }
            _ => {}
        }
        None
    }

    async fn handle_command(&mut self, command: Command, sink: &mut WsSink) -> Option<Outcome> {
        match command {
            Command::Close => {
                self.closed = true;
                let _ = sink.close().await;
                Some(Outcome::Stop {
                    code: None,
                    reason: "closed by the app".to_owned(),
                })
            }
            Command::Json(value) => {
                self.note_control(&value);
                match send_text_sink(sink, &value).await {
                    Ok(()) => None,
                    Err(reason) => Some(Outcome::Reconnect {
                        code: None,
                        reason,
                        resume: true,
                    }),
                }
            }
            Command::Audio(frame) => {
                let payload = self.encode_audio(frame.channel, &frame.pcm);
                match sink.send(Message::Binary(payload.into())).await {
                    Ok(()) => None,
                    Err(err) => Some(Outcome::Reconnect {
                        code: None,
                        reason: err.to_string(),
                        resume: true,
                    }),
                }
            }
        }
    }

    async fn send_sticky(&mut self, sink: &mut WsSink) -> Result<(), String> {
        let sticky = self.sticky.lock().expect("sticky mutex").clone();
        if let Some(config) = sticky.config {
            send_text_sink(sink, &config).await?;
        }
        for profile in sticky.profiles {
            send_text_sink(sink, &profile).await?;
        }
        if let Some(workspace) = sticky.workspace {
            send_text_sink(sink, &workspace).await?;
        }
        Ok(())
    }

    async fn replay(&mut self, sink: &mut WsSink) -> Result<(), String> {
        if self.voice_active {
            let start = self
                .last_voice_start
                .clone()
                .unwrap_or_else(|| json!({"type": "voice.start"}));
            self.seq = [0, 0];
            send_text_sink(sink, &start).await?;
        }
        if self.dictation_active {
            let start = self
                .last_dictation_start
                .clone()
                .unwrap_or_else(|| json!({"type": "dictation.start"}));
            self.seq[1] = 0;
            send_text_sink(sink, &start).await?;
        }

        while let Some(buffered) = self.ring.pop_front() {
            let payload = self.encode_audio(buffered.channel, &buffered.pcm);
            sink.send(Message::Binary(payload.into()))
                .await
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    async fn send_auth_refresh(&mut self, sink: &mut WsSink) {
        // Force a real rotation instead of reusing a still-valid cached token:
        // `auth.refresh` must carry a freshly issued access token (C3).
        match self.auth.refresh_access_token().await {
            Ok(token) => {
                let frame = json!({"type": "auth.refresh", "token": token});
                let _ = send_text_sink(sink, &frame).await;
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not refresh the access token for auth.refresh");
            }
        }
    }

    fn note_control(&mut self, value: &Value) {
        match value.get("type").and_then(Value::as_str) {
            Some("voice.start") => {
                self.seq = [0, 0];
                self.voice_active = true;
                self.last_voice_start = Some(value.clone());
            }
            Some("voice.stop") => {
                self.voice_active = false;
            }
            Some("dictation.start") => {
                self.seq[1] = 0;
                self.dictation_active = true;
                self.last_dictation_start = Some(value.clone());
            }
            Some("dictation.stop") => {
                self.dictation_active = false;
            }
            _ => {}
        }
    }

    fn encode_audio(&mut self, channel: u8, pcm: &[u8; 1024]) -> Vec<u8> {
        let index = if channel == MIC_CHANNEL { 1 } else { 0 };
        let sequence = self.seq[index];
        self.seq[index] = sequence.wrapping_add(1);

        let mut payload = Vec::with_capacity(FRAME_BYTES);
        payload.push(if channel == MIC_CHANNEL {
            MIC_CHANNEL
        } else {
            USER_CHANNEL
        });
        payload.extend_from_slice(&sequence.to_be_bytes());
        payload.extend_from_slice(pcm);
        payload
    }

    fn buffer(&mut self, frame: AudioFrame) {
        let now = StdInstant::now();
        self.ring.push_back(Buffered {
            channel: frame.channel,
            pcm: frame.pcm,
            at: now,
        });
        while let Some(front) = self.ring.front() {
            if now.duration_since(front.at) > RING_DURATION {
                self.ring.pop_front();
            } else {
                break;
            }
        }
    }

    async fn apply_outcome(&mut self, outcome: Outcome, attempt: &mut usize) -> bool {
        match outcome {
            Outcome::Reconnect {
                code,
                reason,
                resume,
            } => {
                if !resume {
                    self.resume = None;
                }
                self.emit(RealtimeEvent::Disconnected {
                    code,
                    reason,
                    will_retry: true,
                });
                self.backoff(attempt).await
            }
            Outcome::RefreshAuth { code, reason } => {
                self.emit(RealtimeEvent::Disconnected {
                    code,
                    reason,
                    will_retry: true,
                });
                if self.auth_refreshed {
                    self.emit(RealtimeEvent::Fatal(FatalReason::NeedsLogin));
                    return false;
                }
                self.auth_refreshed = true;
                if self.auth.refresh_access_token().await.is_err() {
                    self.emit(RealtimeEvent::Fatal(FatalReason::NeedsLogin));
                    return false;
                }
                self.backoff(attempt).await
            }
            Outcome::Fatal(reason) => {
                self.emit(RealtimeEvent::Fatal(reason));
                false
            }
            Outcome::Stop { code, reason } => {
                self.emit(RealtimeEvent::Disconnected {
                    code,
                    reason,
                    will_retry: false,
                });
                false
            }
        }
    }

    async fn backoff(&mut self, attempt: &mut usize) -> bool {
        let delay = self.config.backoff.delay(*attempt);
        *attempt += 1;
        self.wait(delay).await
    }

    /// Sleep for `delay`, still draining commands so audio is buffered while
    /// disconnected. Returns false when the handle was dropped or closed.
    async fn wait(&mut self, delay: Duration) -> bool {
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => return true,
                command = self.commands.recv() => {
                    match command {
                        Some(Command::Close) => {
                            self.closed = true;
                            return false;
                        }
                        Some(Command::Audio(frame)) => self.buffer(*frame),
                        Some(Command::Json(value)) => self.note_control(&value),
                        None => return false,
                    }
                }
            }
        }
    }

    fn emit(&self, event: RealtimeEvent) {
        let _ = self.events.send(event);
    }
}

async fn send_text_ws(ws: &mut Ws, value: &Value) -> Result<(), String> {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .map_err(|err| err.to_string())
}

async fn send_text_sink(sink: &mut WsSink, value: &Value) -> Result<(), String> {
    sink.send(Message::Text(value.to_string().into()))
        .await
        .map_err(|err| err.to_string())
}

fn error_outcome(code: &str, message: &str) -> Outcome {
    match code {
        "auth" if message == SIGNED_OUT_CLOSE_REASON => Outcome::Fatal(FatalReason::Revoked),
        "auth" => Outcome::RefreshAuth {
            code: Some(4401),
            reason: message.to_owned(),
        },
        "upgrade" => Outcome::Fatal(FatalReason::UpgradeRequired {
            minimum: message.to_owned(),
        }),
        "notice" => Outcome::Fatal(FatalReason::Notice {
            message: message.to_owned(),
        }),
        "plan" => Outcome::Fatal(FatalReason::Plan {
            message: message.to_owned(),
        }),
        "limit" => Outcome::Fatal(FatalReason::Limit {
            message: message.to_owned(),
        }),
        _ => Outcome::Reconnect {
            code: None,
            reason: format!("hello.error {code}: {message}"),
            resume: false,
        },
    }
}

fn close_outcome(code: Option<u16>, reason: String) -> Outcome {
    match code {
        Some(1000) => Outcome::Stop { code, reason },
        Some(4400) => Outcome::Reconnect {
            code,
            reason,
            resume: false,
        },
        Some(4401) if reason == SIGNED_OUT_CLOSE_REASON => Outcome::Fatal(FatalReason::Revoked),
        Some(4401) => Outcome::RefreshAuth { code, reason },
        Some(4403) => Outcome::Fatal(FatalReason::Protocol { message: reason }),
        Some(4409) => Outcome::Fatal(FatalReason::Replaced),
        Some(4426) => Outcome::Fatal(FatalReason::UpgradeRequired { minimum: reason }),
        _ => Outcome::Reconnect {
            code,
            reason,
            resume: true,
        },
    }
}

/// Seconds since the Unix epoch, saturating at 0 for clocks before 1970.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

/// How long to wait before sending `auth.refresh`, given the server's
/// `token_expires_at` (Unix seconds).
///
/// The desired point is [`REFRESH_MARGIN`] before expiry, clamped to
/// `[MIN_REFRESH_DELAY, MAX_REFRESH_DELAY]` so a bogus or far-future expiry
/// cannot schedule a refresh days away or stampede immediately. All arithmetic
/// saturates, so no input can panic.
fn refresh_delay(token_expires_at: i64) -> Duration {
    refresh_delay_at(token_expires_at, unix_now())
}

fn refresh_delay_at(token_expires_at: i64, now: i64) -> Duration {
    if token_expires_at <= 0 {
        return MAX_REFRESH_DELAY;
    }
    let remaining = token_expires_at.saturating_sub(now);
    let desired = remaining.saturating_sub(REFRESH_MARGIN.as_secs() as i64);
    let clamped = desired.clamp(
        MIN_REFRESH_DELAY.as_secs() as i64,
        MAX_REFRESH_DELAY.as_secs() as i64,
    );
    Duration::from_secs(clamped as u64)
}

fn schedule_from_now(delay: Duration) -> Instant {
    Instant::now()
        .checked_add(delay)
        .unwrap_or_else(Instant::now)
}

fn far_future_instant() -> Instant {
    Instant::now()
        .checked_add(Duration::from_secs(365 * 24 * 60 * 60))
        .unwrap_or_else(Instant::now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_delay_is_clamped_and_never_panics() {
        let now = 1_700_000_000;
        let margin = REFRESH_MARGIN.as_secs() as i64;
        // Missing expiry: schedule at the cap, not immediately.
        assert_eq!(refresh_delay_at(0, now), MAX_REFRESH_DELAY);
        assert_eq!(refresh_delay_at(-1, now), MAX_REFRESH_DELAY);
        // Already expired / within the margin: wait the minimum.
        assert_eq!(refresh_delay_at(now, now), MIN_REFRESH_DELAY);
        assert_eq!(refresh_delay_at(now + 10, now), MIN_REFRESH_DELAY);
        // A normal token: refresh five minutes before expiry.
        assert_eq!(
            refresh_delay_at(now + margin + 100, now),
            Duration::from_secs(100)
        );
        // Absurd values clamp instead of overflowing.
        assert_eq!(refresh_delay_at(i64::MAX, now), MAX_REFRESH_DELAY);
        assert_eq!(
            refresh_delay_at(now + 10 * 24 * 60 * 60, now),
            MAX_REFRESH_DELAY
        );
    }

    #[test]
    fn hello_carries_the_analytics_flag() {
        let mut config = RealtimeConfig::new("wss://rt.example/ws");
        // Default: analytics on.
        let hello = hello_frame(&config, "tok", &None);
        assert_eq!(hello["type"], "hello");
        assert_eq!(hello["analytics"], true);

        // Local analytics off: the server must not send PostHog events.
        config.analytics = false;
        let hello = hello_frame(&config, "tok", &Some("s1".to_owned()));
        assert_eq!(hello["analytics"], false);
        assert_eq!(hello["resume"], "s1");
        // C13/C15: the app announces board and panel-history support.
        assert_eq!(
            hello["features"],
            serde_json::json!(["board", "panel_history"])
        );

        // A caller can opt out of every feature.
        config.features.clear();
        let hello = hello_frame(&config, "tok", &None);
        assert_eq!(hello["features"], serde_json::json!([]));
    }

    #[test]
    fn backoff_matches_the_c3_schedule() {
        let backoff = BackoffSchedule::default();
        assert_eq!(backoff.delay(0), Duration::from_millis(500));
        assert_eq!(backoff.delay(1), Duration::from_secs(1));
        assert_eq!(backoff.delay(2), Duration::from_secs(2));
        assert_eq!(backoff.delay(3), Duration::from_secs(4));
        assert_eq!(backoff.delay(4), Duration::from_secs(5));
        assert_eq!(backoff.delay(99), Duration::from_secs(5));
    }

    #[test]
    fn close_codes_map_to_the_c3_actions() {
        assert!(matches!(
            close_outcome(Some(1001), String::new()),
            Outcome::Reconnect { resume: true, .. }
        ));
        assert!(matches!(
            close_outcome(Some(1006), String::new()),
            Outcome::Reconnect { resume: true, .. }
        ));
        assert!(matches!(
            close_outcome(Some(4400), String::new()),
            Outcome::Reconnect { resume: false, .. }
        ));
        assert!(matches!(
            close_outcome(Some(4401), String::new()),
            Outcome::RefreshAuth { .. }
        ));
        // C8 §4: the revoked-device 4401 is terminal instead of a refresh.
        assert!(matches!(
            close_outcome(Some(4401), SIGNED_OUT_CLOSE_REASON.to_owned()),
            Outcome::Fatal(FatalReason::Revoked)
        ));
        assert!(matches!(
            close_outcome(Some(4409), String::new()),
            Outcome::Fatal(FatalReason::Replaced)
        ));
        assert!(matches!(
            close_outcome(Some(4426), "0.2.0".to_owned()),
            Outcome::Fatal(FatalReason::UpgradeRequired { minimum }) if minimum == "0.2.0"
        ));
        assert!(matches!(
            close_outcome(Some(1000), String::new()),
            Outcome::Stop { .. }
        ));
    }

    #[test]
    fn hello_error_codes_map_to_outcomes() {
        assert!(matches!(
            error_outcome("auth", "x"),
            Outcome::RefreshAuth { .. }
        ));
        // The same revocation message on the handshake is terminal too.
        assert!(matches!(
            error_outcome("auth", SIGNED_OUT_CLOSE_REASON),
            Outcome::Fatal(FatalReason::Revoked)
        ));
        assert!(matches!(
            error_outcome("upgrade", "0.2.0"),
            Outcome::Fatal(FatalReason::UpgradeRequired { minimum }) if minimum == "0.2.0"
        ));
        assert!(matches!(
            error_outcome("notice", "n"),
            Outcome::Fatal(FatalReason::Notice { .. })
        ));
        assert!(matches!(
            error_outcome("plan", "p"),
            Outcome::Fatal(FatalReason::Plan { .. })
        ));
        assert!(matches!(
            error_outcome("limit", "l"),
            Outcome::Fatal(FatalReason::Limit { .. })
        ));
    }
}
