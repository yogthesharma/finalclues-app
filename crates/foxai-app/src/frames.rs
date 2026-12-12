//! The server frames fox-app understands (contract C3 and
//! `contracts/protocol-types.json`).
//!
//! Every frame is parsed from the JSON sent by fox-realtime. Frames whose
//! `type` is unknown, or whose body cannot be parsed, fall back to
//! [`ServerFrame::Other`] so an older/newer server can never crash the app.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `hello.ok`: the server accepted the handshake (C3).
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HelloOk {
    /// Session id, used to resume after a dropped connection.
    pub session_id: String,
    /// True when this connection resumed an earlier session.
    pub resumed: bool,
    /// Server version string.
    pub server_version: String,
    /// Voice minutes left; `-1` means unlimited.
    pub mins_left: i64,
    /// Access token expiry as a Unix timestamp.
    pub token_expires_at: i64,
}

/// `hello.error`: the handshake was refused (C3). `code` is one of `auth`,
/// `upgrade`, `notice`, `plan` or `limit`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HelloError {
    /// Machine-readable reason.
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Any additional fields the server sent.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.answer.delta`: a streamed chunk of a voice answer.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatAnswerDelta {
    /// Turn this answer belongs to.
    pub turn_id: String,
    /// Streamed text chunk.
    pub delta: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.answer.done`: the final text of a voice answer.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatAnswerDone {
    /// Turn this answer belongs to.
    pub turn_id: String,
    /// Final answer markdown.
    pub text: String,
    /// Model that produced the answer.
    pub model: String,
    /// True when the fallback model was used.
    pub used_fallback: bool,
    /// End-to-end latency in milliseconds.
    pub latency_ms: i64,
    /// Confidence marker from the server: `"low"` when the model is unsure,
    /// omitted when it is confident. An older app ignores it.
    pub confidence: Option<String>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.answer.error`: the voice answer failed.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatAnswerError {
    /// Turn this answer belongs to.
    pub turn_id: String,
    /// Machine-readable error code.
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `window.start`: a primary or secondary panel is about to be rendered.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowStart {
    /// `primary` or `secondary`.
    pub window: String,
    /// Rendering action (`none`, `replace`, …).
    pub action: String,
    /// Panel view (`project`, …).
    pub view: String,
    /// Turn this window belongs to.
    pub turn_id: String,
    /// Panel title, when the backend provides one.
    pub title: String,
    /// Classification confidence, when provided.
    pub confidence: Option<f64>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `window.delta`: a streamed chunk of a primary panel.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowDelta {
    /// `primary` or `secondary`.
    pub window: String,
    /// Turn this window belongs to.
    pub turn_id: String,
    /// Streamed text chunk.
    pub delta: String,
    /// Rendering action.
    pub action: String,
    /// Panel title.
    pub title: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `window.done`: the final markdown of a panel.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowDone {
    /// `primary` or `secondary`.
    pub window: String,
    /// Turn this window belongs to.
    pub turn_id: String,
    /// Final markdown.
    pub markdown: String,
    /// Panel title.
    pub title: String,
    /// Confidence marker from the server: `"low"` when the model is unsure,
    /// omitted when it is confident.
    pub confidence: Option<String>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `window.error`: a panel failed or was cancelled.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowError {
    /// `primary` or `secondary`.
    pub window: String,
    /// Turn this window belongs to.
    pub turn_id: String,
    /// Machine-readable error code.
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `topic`: the AI's short name for the current discussion.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Topic {
    /// A few words, such as "URL shortener design".
    pub title: String,
}

/// `window.focus`: highlight one mermaid node (empty clears the highlight).
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowFocus {
    /// Mermaid node id.
    pub node: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `window.close`: the backend asks to close a panel.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowClose {
    /// Panel to close.
    pub window: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `transcript.partial`: live, incomplete interviewer text.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TranscriptPartial {
    /// Turn this transcript belongs to.
    pub turn_id: String,
    /// Partial text.
    pub text: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `transcript.segment`: a completed interviewer segment.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TranscriptSegment {
    /// Turn this transcript belongs to.
    pub turn_id: String,
    /// Segment text.
    pub text: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `transcript.turn_end`: the interviewer finished a turn.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TranscriptTurnEnd {
    /// Turn this transcript belongs to.
    pub turn_id: String,
    /// Full turn text.
    pub text: String,
    /// Why the turn ended.
    pub reason: String,
    /// True when the turn was ignored.
    pub ignored: bool,
    /// True when the turn was merged into an earlier one.
    pub merged: bool,
    /// True when the turn was recited back.
    pub recited: bool,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `screen.capture`: the server asks for a screenshot, optionally answering a
/// specific turn (C3, "screen.capture").
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ScreenCapture {
    /// Optional prompt the answer should address.
    pub prompt: String,
    /// Turn this capture answers, when it belongs to one.
    pub turn_id: String,
    /// True when only the prompt should be answered, without touching the panel.
    pub answer_only: bool,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `voice.status`: system-audio capture state.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct VoiceStatus {
    /// `idle`, `starting`, `listening`, `stopping`, …
    pub state: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `dictation.status`: microphone dictation state.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct DictationStatus {
    /// `idle`, `recording`, `transcribing`, `done`, …
    pub state: String,
    /// Transcribed text, present on `done`.
    pub text: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `memory.used`: the server used notes from earlier meetings for this turn.///
/// The frame is deliberately tolerant: `titles`/`dates` may be arrays or a
/// single string, and any other fields are kept in `extra`, so an older app
/// never drops an otherwise useful frame.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct MemoryUsed {
    /// Turn the notes were used for.
    pub turn_id: String,
    /// Number of earlier meetings that contributed notes.
    pub count: i64,
    /// Titles of those meetings, when the server names them.
    #[serde(deserialize_with = "deserialize_string_list")]
    pub titles: Vec<String>,
    /// Dates of those meetings, when the server provides them.
    #[serde(deserialize_with = "deserialize_string_list")]
    pub dates: Vec<String>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Read an optional array of strings (or a single string) defensively.
fn deserialize_string_list<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text),
                Value::Object(object) => object
                    .get("title")
                    .or_else(|| object.get("date"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                _ => None,
            })
            .collect(),
        Some(Value::String(text)) if !text.is_empty() => vec![text],
        _ => Vec::new(),
    })
}

/// `meeting.mode`: the server's authoritative mode after a switch.
///
/// The echo carries `id: null`; the ack for the switch is a plain `ack`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct MeetingModeFrame {
    /// `"notes"` or `"assist"`.
    pub mode: String,
    /// Request id on an ack-style frame; null on the server echo.
    pub id: Option<String>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.reply.delta`: a streamed chunk of a typed answer.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatReplyDelta {
    /// Job id.
    pub id: String,
    /// Streamed text chunk.
    pub delta: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.reply.done`: the final text of a typed answer.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatReplyDone {
    /// Job id.
    pub id: String,
    /// Final answer markdown.
    pub text: String,
    /// Model that produced the answer.
    pub model: String,
    /// True when the fallback model was used.
    pub used_fallback: bool,
    /// Confidence marker from the server: `"low"` when the model is unsure,
    /// omitted when it is confident.
    pub confidence: Option<String>,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `chat.reply.error`: a typed answer failed; `code` may be `mode_notes`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatReplyError {
    /// Job id.
    pub id: String,
    /// Machine-readable code (`mode_notes`, `cancelled`, …).
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `status`: a generic state frame. The body is passed through unchanged.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Status {
    /// Optional state name.
    pub state: String,
    /// Optional detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `job.delta`: progress on a background job.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct JobDelta {
    /// Job id (string or number; kept as JSON).
    pub id: Value,
    /// Streamed progress text.
    pub delta: Value,
    /// Progress fraction, when provided.
    pub progress: Value,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `job.result`: a background job finished.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct JobResult {
    /// Job id (string or number; kept as JSON).
    pub id: Value,
    /// Job result payload.
    pub result: Value,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `job.error`: a background job failed.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct JobError {
    /// Job id (string or number; kept as JSON).
    pub id: Value,
    /// Machine-readable error code.
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// `error`: a top-level error frame.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ErrorFrame {
    /// Machine-readable error code.
    pub code: String,
    /// Human-readable detail.
    pub message: String,
    /// Remaining fields.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// A parsed server frame, or [`ServerFrame::Other`] for anything unknown.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerFrame {
    /// `hello.ok`
    HelloOk(HelloOk),
    /// `hello.error`
    HelloError(HelloError),
    /// `chat.answer.delta`
    ChatAnswerDelta(ChatAnswerDelta),
    /// `chat.answer.done`
    ChatAnswerDone(ChatAnswerDone),
    /// `chat.answer.error`
    ChatAnswerError(ChatAnswerError),
    /// `window.start`
    WindowStart(WindowStart),
    /// `window.delta`
    WindowDelta(WindowDelta),
    /// `window.done`
    WindowDone(WindowDone),
    /// `window.error`
    WindowError(WindowError),
    /// `window.focus`
    WindowFocus(WindowFocus),
    /// `topic`: the AI's short name for the current discussion.
    Topic(Topic),
    /// `window.close`
    WindowClose(WindowClose),
    /// `transcript.partial`
    TranscriptPartial(TranscriptPartial),
    /// `transcript.segment`
    TranscriptSegment(TranscriptSegment),
    /// `transcript.turn_end`
    TranscriptTurnEnd(TranscriptTurnEnd),
    /// `voice.status`
    VoiceStatus(VoiceStatus),
    /// `screen.capture`
    ScreenCapture(ScreenCapture),
    /// `dictation.status`
    DictationStatus(DictationStatus),
    /// `memory.used`: notes from earlier meetings were used.
    MemoryUsed(MemoryUsed),
    /// `meeting.mode`: the server echoed the authoritative mode.
    MeetingMode(MeetingModeFrame),
    /// `chat.reply.delta`
    ChatReplyDelta(ChatReplyDelta),
    /// `chat.reply.done`
    ChatReplyDone(ChatReplyDone),
    /// `chat.reply.error`
    ChatReplyError(ChatReplyError),
    /// `status`
    Status(Status),
    /// `job.delta`
    JobDelta(JobDelta),
    /// `job.result`
    JobResult(JobResult),
    /// `job.error`
    JobError(JobError),
    /// `error`
    Error(ErrorFrame),
    /// Any frame type this build does not know.
    Other(Value),
}

macro_rules! parse_frame {
    ($value:expr; $($tag:literal => $variant:ident($ty:ty)),* $(,)?) => {{
        let value: Value = $value;
        match value.get("type").and_then(Value::as_str) {
            $(
                Some($tag) => match serde_json::from_value::<$ty>(value.clone()) {
                    Ok(frame) => ServerFrame::$variant(frame),
                    Err(_) => ServerFrame::Other(value),
                },
            )*
            _ => ServerFrame::Other(value),
        }
    }};
}

impl ServerFrame {
    /// Parse a server frame from a JSON value. Never fails: unknown or
    /// malformed frames become [`ServerFrame::Other`].
    pub fn from_value(value: Value) -> Self {
        parse_frame!(value;
            "hello.ok" => HelloOk(HelloOk),
            "hello.error" => HelloError(HelloError),
            "chat.answer.delta" => ChatAnswerDelta(ChatAnswerDelta),
            "chat.answer.done" => ChatAnswerDone(ChatAnswerDone),
            "chat.answer.error" => ChatAnswerError(ChatAnswerError),
            "window.start" => WindowStart(WindowStart),
            "window.delta" => WindowDelta(WindowDelta),
            "window.done" => WindowDone(WindowDone),
            "window.error" => WindowError(WindowError),
            "window.focus" => WindowFocus(WindowFocus),
            "topic" => Topic(Topic),
            "window.close" => WindowClose(WindowClose),
            "transcript.partial" => TranscriptPartial(TranscriptPartial),
            "transcript.segment" => TranscriptSegment(TranscriptSegment),
            "transcript.turn_end" => TranscriptTurnEnd(TranscriptTurnEnd),
            "voice.status" => VoiceStatus(VoiceStatus),
            "screen.capture" => ScreenCapture(ScreenCapture),
            "dictation.status" => DictationStatus(DictationStatus),
            "memory.used" => MemoryUsed(MemoryUsed),
            "meeting.mode" => MeetingMode(MeetingModeFrame),
            "chat.reply.delta" => ChatReplyDelta(ChatReplyDelta),
            "chat.reply.done" => ChatReplyDone(ChatReplyDone),
            "chat.reply.error" => ChatReplyError(ChatReplyError),
            "status" => Status(Status),
            "job.delta" => JobDelta(JobDelta),
            "job.result" => JobResult(JobResult),
            "job.error" => JobError(JobError),
            "error" => Error(ErrorFrame),
        )
    }

    /// The frame's `type` string, when the frame was recognised.
    pub fn type_name(&self) -> Option<&'static str> {
        Some(match self {
            Self::HelloOk(_) => "hello.ok",
            Self::HelloError(_) => "hello.error",
            Self::ChatAnswerDelta(_) => "chat.answer.delta",
            Self::ChatAnswerDone(_) => "chat.answer.done",
            Self::ChatAnswerError(_) => "chat.answer.error",
            Self::WindowStart(_) => "window.start",
            Self::WindowDelta(_) => "window.delta",
            Self::WindowDone(_) => "window.done",
            Self::WindowError(_) => "window.error",
            Self::WindowFocus(_) => "window.focus",
            Self::Topic(_) => "topic",
            Self::WindowClose(_) => "window.close",
            Self::TranscriptPartial(_) => "transcript.partial",
            Self::TranscriptSegment(_) => "transcript.segment",
            Self::TranscriptTurnEnd(_) => "transcript.turn_end",
            Self::VoiceStatus(_) => "voice.status",
            Self::ScreenCapture(_) => "screen.capture",
            Self::DictationStatus(_) => "dictation.status",
            Self::MemoryUsed(_) => "memory.used",
            Self::MeetingMode(_) => "meeting.mode",
            Self::ChatReplyDelta(_) => "chat.reply.delta",
            Self::ChatReplyDone(_) => "chat.reply.done",
            Self::ChatReplyError(_) => "chat.reply.error",
            Self::Status(_) => "status",
            Self::JobDelta(_) => "job.delta",
            Self::JobResult(_) => "job.result",
            Self::JobError(_) => "job.error",
            Self::Error(_) => "error",
            Self::Other(_) => return None,
        })
    }
}

impl<'de> Deserialize<'de> for ServerFrame {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::from_value(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: Value) -> ServerFrame {
        ServerFrame::from_value(value)
    }

    #[test]
    fn hello_ok_and_error_parse() {
        assert!(matches!(
            parse(json!({"type": "hello.ok", "session_id": "s_1", "resumed": false,
                        "server_version": "0.1.0", "mins_left": 512, "token_expires_at": 1796000000})),
            ServerFrame::HelloOk(HelloOk { ref session_id, mins_left: 512, .. }) if session_id == "s_1"
        ));

        match parse(json!({"type": "hello.error", "code": "notice", "message": "accept v1"})) {
            ServerFrame::HelloError(error) => {
                assert_eq!(error.code, "notice");
                assert_eq!(error.message, "accept v1");
            }
            other => panic!("expected hello.error, got {other:?}"),
        }
    }

    #[test]
    fn chat_answer_frames_parse() {
        match parse(json!({"type": "chat.answer.delta", "turn_id": "t1", "delta": "Hel"})) {
            ServerFrame::ChatAnswerDelta(frame) => {
                assert_eq!(frame.turn_id, "t1");
                assert_eq!(frame.delta, "Hel");
            }
            other => panic!("expected chat.answer.delta, got {other:?}"),
        }

        match parse(
            json!({"type": "chat.answer.done", "turn_id": "t1", "text": "Hello",
                            "model": "m", "used_fallback": true, "latency_ms": 120}),
        ) {
            ServerFrame::ChatAnswerDone(frame) => {
                assert_eq!(frame.text, "Hello");
                assert!(frame.used_fallback);
                assert_eq!(frame.latency_ms, 120);
            }
            other => panic!("expected chat.answer.done, got {other:?}"),
        }

        assert!(matches!(
            parse(json!({"type": "chat.answer.error", "code": "cancelled", "message": "stop"})),
            ServerFrame::ChatAnswerError(ChatAnswerError { ref code, .. }) if code == "cancelled"
        ));
    }

    #[test]
    fn answer_confidence_is_optional_and_parsed_when_present() {
        // A confident answer omits the field entirely.
        match parse(json!({"type": "chat.answer.done", "turn_id": "t1", "text": "Sure"})) {
            ServerFrame::ChatAnswerDone(frame) => assert!(frame.confidence.is_none()),
            other => panic!("expected chat.answer.done, got {other:?}"),
        }
        // `confidence: "low"` is carried through unchanged.
        match parse(json!({
            "type": "chat.answer.done", "turn_id": "t1", "text": "Maybe",
            "confidence": "low"
        })) {
            ServerFrame::ChatAnswerDone(frame) => {
                assert_eq!(frame.confidence.as_deref(), Some("low"));
            }
            other => panic!("expected chat.answer.done, got {other:?}"),
        }
        // Panel answers carry it too.
        match parse(json!({
            "type": "window.done", "window": "primary", "turn_id": "t2",
            "markdown": "Maybe", "confidence": "low"
        })) {
            ServerFrame::WindowDone(frame) => {
                assert_eq!(frame.confidence.as_deref(), Some("low"));
            }
            other => panic!("expected window.done, got {other:?}"),
        }
        // Typed answers share the same optional field.
        match parse(json!({
            "type": "chat.reply.done", "id": "ask-1", "text": "Maybe",
            "model": "m", "confidence": "low"
        })) {
            ServerFrame::ChatReplyDone(frame) => {
                assert_eq!(frame.confidence.as_deref(), Some("low"));
            }
            other => panic!("expected chat.reply.done, got {other:?}"),
        }
    }

    #[test]
    fn window_frames_parse() {
        match parse(
            json!({"type": "window.start", "window": "primary", "action": "replace",
                            "view": "project", "turn_id": "t1", "confidence": 0.9, "title": "Title"}),
        ) {
            ServerFrame::WindowStart(frame) => {
                assert_eq!(frame.window, "primary");
                assert_eq!(frame.view, "project");
                assert_eq!(frame.confidence, Some(0.9));
            }
            other => panic!("expected window.start, got {other:?}"),
        }

        match parse(
            json!({"type": "window.delta", "window": "primary", "turn_id": "t1",
                            "delta": "```mermaid", "action": "append", "title": "T"}),
        ) {
            ServerFrame::WindowDelta(frame) => assert_eq!(frame.delta, "```mermaid"),
            other => panic!("expected window.delta, got {other:?}"),
        }

        match parse(
            json!({"type": "window.done", "window": "primary", "turn_id": "t1",
                            "markdown": "# Done"}),
        ) {
            ServerFrame::WindowDone(frame) => assert_eq!(frame.markdown, "# Done"),
            other => panic!("expected window.done, got {other:?}"),
        }

        assert!(matches!(
            parse(json!({"type": "window.error", "window": "primary", "code": "cancelled"})),
            ServerFrame::WindowError(WindowError { ref code, .. }) if code == "cancelled"
        ));
        assert!(matches!(
            parse(json!({"type": "window.focus", "node": "A"})),
            ServerFrame::WindowFocus(WindowFocus { ref node, .. }) if node == "A"
        ));
        assert!(matches!(
            parse(json!({"type": "window.close", "window": "secondary"})),
            ServerFrame::WindowClose(_)
        ));
    }

    #[test]
    fn transcript_and_voice_frames_parse() {
        assert!(matches!(
            parse(json!({"type": "transcript.partial", "turn_id": "t1", "text": "so"})),
            ServerFrame::TranscriptPartial(_)
        ));
        assert!(matches!(
            parse(json!({"type": "transcript.segment", "turn_id": "t1", "text": "so then"})),
            ServerFrame::TranscriptSegment(_)
        ));
        match parse(
            json!({"type": "transcript.turn_end", "turn_id": "t1", "text": "done",
                            "reason": "silence", "ignored": false, "merged": true, "recited": false}),
        ) {
            ServerFrame::TranscriptTurnEnd(frame) => assert!(frame.merged),
            other => panic!("expected transcript.turn_end, got {other:?}"),
        }
        assert!(matches!(
            parse(json!({"type": "voice.status", "state": "listening", "message": "Listening"})),
            ServerFrame::VoiceStatus(_)
        ));
        assert!(matches!(
            parse(json!({"type": "dictation.status", "state": "done", "text": "hello"})),
            ServerFrame::DictationStatus(_)
        ));
    }

    #[test]
    fn memory_used_parses_titles_and_dates_defensively() {
        match parse(json!({
            "type": "memory.used", "turn_id": "t1", "count": 2,
            "titles": ["Weekly sync", "Design review"],
            "dates": ["2026-12-01", "2026-12-04"],
        })) {
            ServerFrame::MemoryUsed(frame) => {
                assert_eq!(frame.turn_id, "t1");
                assert_eq!(frame.count, 2);
                assert_eq!(frame.titles, vec!["Weekly sync", "Design review"]);
                assert_eq!(frame.dates, vec!["2026-12-01", "2026-12-04"]);
            }
            other => panic!("expected memory.used, got {other:?}"),
        }

        // A single string and an unexpected shape still yield a usable frame.
        match parse(json!({
            "type": "memory.used", "count": 1, "titles": "Weekly sync",
            "dates": {"unexpected": true},
        })) {
            ServerFrame::MemoryUsed(frame) => {
                assert_eq!(frame.titles, vec!["Weekly sync"]);
                assert!(frame.dates.is_empty());
            }
            other => panic!("expected memory.used, got {other:?}"),
        }
        assert!(matches!(
            parse(json!({"type": "memory.used"})),
            ServerFrame::MemoryUsed(_)
        ));
    }

    #[test]
    fn meeting_mode_and_typed_reply_frames_parse() {
        match parse(json!({"type": "meeting.mode", "mode": "notes", "id": null})) {
            ServerFrame::MeetingMode(frame) => {
                assert_eq!(frame.mode, "notes");
                assert!(frame.id.is_none());
            }
            other => panic!("expected meeting.mode, got {other:?}"),
        }
        match parse(json!({"type": "meeting.mode", "mode": "assist", "id": "mode-1"})) {
            ServerFrame::MeetingMode(frame) => assert_eq!(frame.id.as_deref(), Some("mode-1")),
            other => panic!("expected meeting.mode, got {other:?}"),
        }
        match parse(
            json!({"type": "chat.reply.error", "id": "ask-1", "code": "mode_notes",
                           "message": "Notes mode only transcribes."}),
        ) {
            ServerFrame::ChatReplyError(frame) => {
                assert_eq!(frame.id, "ask-1");
                assert_eq!(frame.code, "mode_notes");
            }
            other => panic!("expected chat.reply.error, got {other:?}"),
        }
    }

    #[test]
    fn status_job_and_error_frames_parse() {
        assert!(matches!(
            parse(json!({"type": "status", "state": "connected", "message": "ok", "extra": 1})),
            ServerFrame::Status(_)
        ));
        assert!(matches!(
            parse(json!({"type": "job.delta", "id": "j1", "delta": "half", "progress": 0.5})),
            ServerFrame::JobDelta(_)
        ));
        assert!(matches!(
            parse(json!({"type": "job.result", "id": "j1", "result": {"ok": true}})),
            ServerFrame::JobResult(_)
        ));
        match parse(json!({"type": "job.error", "id": "j1", "code": "bad", "message": "no"})) {
            ServerFrame::JobError(frame) => assert_eq!(frame.code, "bad"),
            other => panic!("expected job.error, got {other:?}"),
        }
        assert!(matches!(
            parse(json!({"type": "error", "code": "boom", "message": "bad"})),
            ServerFrame::Error(_)
        ));
    }

    #[test]
    fn unknown_and_malformed_frames_fall_back_to_other() {
        assert!(matches!(
            parse(json!({"type": "future.frame", "x": 1})),
            ServerFrame::Other(_)
        ));
        // A known type with missing optional fields still parses: every
        // field defaults, so an older/newer server cannot break routing.
        assert!(matches!(
            parse(json!({"type": "window.delta"})),
            ServerFrame::WindowDelta(_)
        ));
        assert!(matches!(
            parse(json!({"no": "type"})),
            ServerFrame::Other(_)
        ));

        // `screen.capture` is a known server frame (protocol-types.json).
        let screen = parse(json!({"type": "screen.capture", "turn_id": "t1"}));
        assert!(matches!(screen, ServerFrame::ScreenCapture(_)));
        match parse(
            json!({"type": "screen.capture", "prompt": "look", "turn_id": "t1", "answer_only": true}),
        ) {
            ServerFrame::ScreenCapture(frame) => {
                assert_eq!(frame.prompt, "look");
                assert_eq!(frame.turn_id, "t1");
                assert!(frame.answer_only);
            }
            other => panic!("expected screen.capture, got {other:?}"),
        }
    }

    #[test]
    fn type_name_covers_known_frames() {
        let names = [
            json!({"type": "hello.ok"}),
            json!({"type": "hello.error"}),
            json!({"type": "chat.answer.delta"}),
            json!({"type": "chat.answer.done"}),
            json!({"type": "chat.answer.error"}),
            json!({"type": "window.start"}),
            json!({"type": "window.delta"}),
            json!({"type": "window.done"}),
            json!({"type": "window.error"}),
            json!({"type": "window.focus"}),
            json!({"type": "window.close"}),
            json!({"type": "transcript.partial"}),
            json!({"type": "transcript.segment"}),
            json!({"type": "transcript.turn_end"}),
            json!({"type": "voice.status"}),
            json!({"type": "screen.capture"}),
            json!({"type": "dictation.status"}),
            json!({"type": "memory.used"}),
            json!({"type": "meeting.mode"}),
            json!({"type": "chat.reply.delta"}),
            json!({"type": "chat.reply.done"}),
            json!({"type": "chat.reply.error"}),
            json!({"type": "status"}),
            json!({"type": "job.delta"}),
            json!({"type": "job.result"}),
            json!({"type": "job.error"}),
            json!({"type": "error"}),
        ];
        for value in names {
            let expected = value["type"].as_str().expect("type").to_owned();
            let frame = parse(value);
            assert_eq!(
                frame.type_name(),
                Some(expected.as_str()),
                "frame {expected}"
            );
        }
        assert_eq!(parse(json!({"type": "nope"})).type_name(), None);
    }
}
