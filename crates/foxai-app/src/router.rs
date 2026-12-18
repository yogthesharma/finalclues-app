//! Turns parsed [`ServerFrame`]s into Tauri events for the FinalClues windows.
//!
//! This is the Rust port of the legacy Electron `main/backend-bridge.js`
//! dispatch table: each frame type produces the same window updates the
//! renderers used to receive over Electron IPC. The presentation layer is
//! abstracted behind [`WindowEmitter`] so the routing decisions are unit tested
//! without a windowing system.
//!
//! A primary panel answer carries a `view` (`window.start`); the router maps it
//! to the overlay tab the content belongs to and forwards both with every
//! [`window-delta`](FrameRouter::window_delta) and
//! [`display-llm-response`](FrameRouter::window_done), so the page never has to
//! guess where a chunk of markdown goes.

use std::collections::{HashMap, VecDeque};

use serde::Serialize;
use serde_json::{Value, json};

use crate::frames::ServerFrame;
use crate::mapping;

/// A window (or all windows) an event can be delivered to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowTarget {
    /// The overlay (`overlay.html`).
    Overlay,
    /// The settings/account view in the single overlay window.
    Settings,
    /// Every open window.
    All,
}

/// The tab of the overlay's detail area a primary answer belongs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    /// `workflow`: diagrams.
    Design,
    /// `code` and `project`: code.
    Code,
    /// `qa`, `mcq`, `intro`, `story` and everything unknown: notes.
    Notes,
}

impl Tab {
    /// The `data-tab` value the page uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Tab::Design => "design",
            Tab::Code => "code",
            Tab::Notes => "notes",
        }
    }
}

/// The tab a `window.start` view lands in.
pub fn tab_for_view(view: &str) -> Tab {
    match view.trim().to_ascii_lowercase().as_str() {
        "workflow" => Tab::Design,
        "code" | "project" => Tab::Code,
        _ => Tab::Notes,
    }
}

/// Add an optional `confidence` marker to an emitted payload.
///
/// The field is omitted when the model was confident, matching the C3 wire
/// contract; the page treats a missing value as "confident".
fn with_confidence(mut payload: Value, confidence: &Option<String>) -> Value {
    if let Some(confidence) = confidence {
        payload["confidence"] = Value::from(confidence.clone());
    }
    payload
}

/// The presentation layer the router talks to.
pub trait WindowEmitter: Send + Sync {
    /// Deliver `event` with `payload` to `target`.
    fn emit(&self, target: WindowTarget, event: &str, payload: Value);
    /// Reveal a hidden window (no-op by default so tests need not implement it).
    fn reveal(&self, target: WindowTarget) {
        let _ = target;
    }
}

/// Per-turn routing state, mirroring the fields backend-bridge.js kept on the
/// application controller.
#[derive(Debug, Default)]
pub struct FrameRouter {
    voice_active: bool,
    voice_answer_started: Option<String>,
    window_turn_views: HashMap<String, String>,
    /// Insertion order of `window_turn_views`, oldest first, so eviction
    /// removes the real oldest entry (a `HashMap` has no order).
    turn_order: VecDeque<String>,
    last_stream_turn_id: Option<String>,
    dictation_id_seq: u64,
    dictation_pending_text: Option<String>,
}

const MAX_TURN_VIEWS: usize = 64;

impl FrameRouter {
    /// Create a router with no in-flight turn state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Route one frame, emitting the same events the legacy bridge produced.
    pub fn route(&mut self, frame: &ServerFrame, emitter: &dyn WindowEmitter) {
        match frame {
            ServerFrame::VoiceStatus(frame) => self.voice_status(frame, emitter),
            ServerFrame::ScreenCapture(_) => {
                // Automatic screenshots are captured and answered by the
                // session, which has the capture backend; the window router has
                // nothing to render for the request itself.
            }
            ServerFrame::BoardSnapshot(frame) => {
                // C13: the server is the source of truth; the page replaces its
                // local boards with the snapshot.
                emitter.emit(
                    WindowTarget::Overlay,
                    "board-snapshot",
                    json!({ "boards": frame.boards, "active": frame.active }),
                );
            }
            ServerFrame::BoardOps(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "board-ops",
                    json!({
                        "board": frame.board,
                        "turn_id": frame.turn_id,
                        "ops": frame.ops,
                    }),
                );
            }
            ServerFrame::BoardActive(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "board-active",
                    json!({ "board": frame.board }),
                );
            }
            ServerFrame::PanelClear(frame) => {
                // C15: the topic judge archived the panel. The page clears the
                // detail area but keeps the archive list for "Earlier".
                emitter.emit(
                    WindowTarget::Overlay,
                    "panel-clear",
                    json!({
                        "reason": frame.reason,
                        "archived": frame.archived,
                    }),
                );
            }
            ServerFrame::PanelHistory(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "panel-history",
                    json!({ "items": frame.items }),
                );
            }
            ServerFrame::ProjectHint(_) => {
                // A hint is a project-detection candidate for the session, not
                // something the page renders.
            }
            ServerFrame::CoachNote(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "coach-note",
                    json!({
                        "id": frame.id,
                        "turn_id": frame.turn_id,
                        "severity": frame.severity,
                        "title": frame.title,
                        "path": frame.path,
                        "line": frame.line,
                        "markdown": frame.markdown,
                        "code": frame.code,
                        "lang": frame.lang,
                    }),
                );
            }
            ServerFrame::CoachResolved(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "coach-resolved",
                    json!({ "id": frame.id }),
                );
            }
            ServerFrame::DictationStatus(frame) => self.dictation_status(frame, emitter),
            ServerFrame::TranscriptSegment(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "transcription-received",
                    json!({ "text": frame.text, "turn_id": frame.turn_id }),
                );
            }
            ServerFrame::TranscriptPartial(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "transcript-partial",
                    json!({ "turn_id": frame.turn_id, "text": frame.text }),
                );
            }
            ServerFrame::TranscriptTurnEnd(frame) => self.turn_end(frame, emitter),
            ServerFrame::ChatAnswerDelta(frame) => self.answer_delta(frame, emitter),
            ServerFrame::ChatAnswerDone(frame) => self.answer_done(frame, emitter),
            ServerFrame::ChatAnswerError(frame) => self.answer_error(frame, emitter),
            ServerFrame::ChatReplyDelta(frame) => self.reply_delta(frame, emitter),
            ServerFrame::ChatReplyDone(frame) => self.reply_done(frame, emitter),
            ServerFrame::ChatReplyError(frame) => self.reply_error(frame, emitter),
            ServerFrame::WindowStart(frame) => self.window_start(frame, emitter),
            ServerFrame::WindowDelta(frame) => self.window_delta(frame, emitter),
            ServerFrame::WindowDone(frame) => self.window_done(frame, emitter),
            ServerFrame::WindowError(frame) => self.window_error(frame, emitter),
            ServerFrame::MeetingMode(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "meeting-mode",
                    json!({ "mode": frame.mode }),
                );
            }
            ServerFrame::MemoryUsed(frame) => {
                let count = if frame.count > 0 {
                    frame.count
                } else {
                    frame.titles.len() as i64
                };
                emitter.emit(
                    WindowTarget::Overlay,
                    "memory-used",
                    json!({
                        "turn_id": frame.turn_id,
                        "count": count,
                        "titles": frame.titles,
                        "dates": frame.dates,
                    }),
                );
            }
            ServerFrame::Topic(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "topic",
                    json!({ "title": frame.title }),
                );
            }
            ServerFrame::WindowFocus(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "llm-focus",
                    json!({ "node": frame.node }),
                );
            }
            ServerFrame::WindowClose(_) => {
                // The overlay stays open; a backend close request is ignored.
            }
            ServerFrame::HelloOk(frame) => {
                emitter.emit(
                    WindowTarget::Settings,
                    "hello-ok",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::HelloError(frame) => {
                emitter.emit(
                    WindowTarget::Settings,
                    "hello-error",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
                // C5: a notice that must be accepted is shown as a card in the
                // overlay (it can be accepted there); the settings window is
                // never opened on the user's behalf.
            }
            ServerFrame::Status(frame) => {
                emitter.emit(
                    WindowTarget::Settings,
                    "status",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::JobDelta(frame) => {
                emitter.emit(
                    WindowTarget::Settings,
                    "job-delta",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::JobResult(frame) => {
                emitter.emit(
                    WindowTarget::Settings,
                    "job-result",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::JobError(frame) => {
                if frame.code == "mode_notes" {
                    self.emit_mode_notes(emitter, &frame.message);
                    return;
                }
                emitter.emit(
                    WindowTarget::Settings,
                    "job-error",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::Error(frame) => {
                if frame.code == "mode_notes" {
                    self.emit_mode_notes(emitter, &frame.message);
                    return;
                }
                emitter.emit(
                    WindowTarget::All,
                    "error",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::Other(value) => {
                tracing::debug!(frame = %value, "ignoring unknown server frame");
            }
        }
    }

    fn voice_status(&mut self, frame: &crate::frames::VoiceStatus, emitter: &dyn WindowEmitter) {
        let active = frame.state == "starting" || frame.state == "listening";
        if active && !self.voice_active {
            emitter.emit(
                WindowTarget::All,
                "recording-started",
                json!({ "source": "system-audio" }),
            );
        } else if !active && self.voice_active {
            emitter.emit(WindowTarget::All, "recording-stopped", json!({}));
        }
        self.voice_active = active;
        if frame.state != "starting" {
            let status = if frame.message.is_empty() {
                frame.state.clone()
            } else {
                frame.message.clone()
            };
            emitter.emit(
                WindowTarget::All,
                "speech-status",
                json!({ "status": status, "available": true }),
            );
        }
    }

    fn dictation_status(
        &mut self,
        frame: &crate::frames::DictationStatus,
        emitter: &dyn WindowEmitter,
    ) {
        if frame.state == "recording" {
            self.dictation_pending_text = None;
        }
        if !frame.state.is_empty() && frame.state != "idle" {
            emitter.emit(
                WindowTarget::All,
                "speech-status",
                json!({ "status": frame.state, "available": true }),
            );
        }
        if frame.state == "done" && !frame.text.is_empty() {
            // Show the candidate's own words before the chat.answer frames for
            // the injected turn arrive. The synthetic id is a deterministic,
            // router-local sequence; the real turn id replaces it on
            // transcript.turn_end.
            self.dictation_pending_text = Some(frame.text.clone());
            let turn_id = self.next_dictation_turn_id();
            emitter.emit(
                WindowTarget::Overlay,
                "transcript-partial",
                json!({
                    "turn_id": turn_id,
                    "text": mapping::format_dictation_transcript(&frame.text),
                }),
            );
        }
    }

    /// A deterministic, router-local id for a synthetic dictation turn.
    ///
    /// A wall-clock id would make routing non-deterministic and could collide
    /// when two dictations land in the same millisecond; a monotonic counter
    /// cannot.
    fn next_dictation_turn_id(&mut self) -> String {
        self.dictation_id_seq += 1;
        format!("dict-{}", self.dictation_id_seq)
    }

    fn turn_end(&mut self, frame: &crate::frames::TranscriptTurnEnd, emitter: &dyn WindowEmitter) {
        if frame.merged && self.voice_answer_started.as_deref() == Some(frame.turn_id.as_str()) {
            self.voice_answer_started = None;
        }
        if let Some(pending) = self.dictation_pending_text.clone()
            && frame.text == pending
        {
            // A dictation turn arrives right after dictation.status "done".
            // Re-key the "You:" line onto the backend's real turn id so it
            // stays attached to the answer that follows (legacy
            // backend-bridge.js).
            self.dictation_pending_text = None;
            emitter.emit(
                WindowTarget::Overlay,
                "transcript-partial",
                json!({
                    "turn_id": frame.turn_id,
                    "text": mapping::format_dictation_transcript(&frame.text),
                }),
            );
        }
    }

    fn answer_delta(
        &mut self,
        frame: &crate::frames::ChatAnswerDelta,
        emitter: &dyn WindowEmitter,
    ) {
        if self.voice_answer_started.as_deref() != Some(frame.turn_id.as_str()) {
            self.voice_answer_started = Some(frame.turn_id.clone());
            emitter.emit(
                WindowTarget::All,
                "transcription-llm-response-start",
                json!({ "messageId": frame.turn_id }),
            );
        }
        emitter.emit(
            WindowTarget::All,
            "transcription-llm-response-chunk",
            json!({ "messageId": frame.turn_id, "delta": frame.delta }),
        );
    }

    fn answer_done(&mut self, frame: &crate::frames::ChatAnswerDone, emitter: &dyn WindowEmitter) {
        self.voice_answer_started = None;
        let payload = with_confidence(
            json!({
                "response": frame.text,
                "messageId": frame.turn_id,
                "metadata": {
                    "model": frame.model,
                    "usedFallback": frame.used_fallback,
                    "latencyMs": frame.latency_ms,
                },
            }),
            &frame.confidence,
        );
        emitter.emit(WindowTarget::All, "transcription-llm-response", payload);
    }

    fn answer_error(
        &mut self,
        frame: &crate::frames::ChatAnswerError,
        emitter: &dyn WindowEmitter,
    ) {
        self.voice_answer_started = None;
        if frame.code == "mode_notes" {
            self.emit_mode_notes(emitter, &frame.message);
            return;
        }
        emitter.emit(
            WindowTarget::Overlay,
            "script-error",
            json!({ "code": frame.code, "message": frame.message }),
        );
        if frame.code != "cancelled" {
            emitter.emit(
                WindowTarget::All,
                "speech-status",
                json!({ "status": format!("Answer failed: {}", frame.message), "available": true }),
            );
        }
    }

    /// A typed question (`chat.reply.*`) streams into the same Say panel as a
    /// spoken answer, keyed by the `chat.ask` job id.
    fn reply_delta(&mut self, frame: &crate::frames::ChatReplyDelta, emitter: &dyn WindowEmitter) {
        if frame.id.is_empty() {
            return;
        }
        if self.voice_answer_started.as_deref() != Some(frame.id.as_str()) {
            self.voice_answer_started = Some(frame.id.clone());
            emitter.emit(
                WindowTarget::All,
                "transcription-llm-response-start",
                json!({ "messageId": frame.id }),
            );
        }
        emitter.emit(
            WindowTarget::All,
            "transcription-llm-response-chunk",
            json!({ "messageId": frame.id, "delta": frame.delta }),
        );
    }

    fn reply_done(&mut self, frame: &crate::frames::ChatReplyDone, emitter: &dyn WindowEmitter) {
        self.voice_answer_started = None;
        let payload = with_confidence(
            json!({
                "response": frame.text,
                "messageId": frame.id,
                "metadata": {
                    "model": frame.model,
                    "usedFallback": frame.used_fallback,
                    "typed": true,
                },
            }),
            &frame.confidence,
        );
        emitter.emit(WindowTarget::All, "transcription-llm-response", payload);
    }

    fn reply_error(&mut self, frame: &crate::frames::ChatReplyError, emitter: &dyn WindowEmitter) {
        self.voice_answer_started = None;
        if frame.code == "mode_notes" {
            self.emit_mode_notes(emitter, &frame.message);
            return;
        }
        if frame.code == "cancelled" {
            return;
        }
        emitter.emit(
            WindowTarget::Overlay,
            "script-error",
            json!({ "code": frame.code, "message": frame.message }),
        );
        emitter.emit(
            WindowTarget::All,
            "speech-status",
            json!({ "status": format!("Answer failed: {}", frame.message), "available": true }),
        );
    }

    /// `mode_notes` is a mode hint, not a failure: show the switch toast.
    fn emit_mode_notes(&self, emitter: &dyn WindowEmitter, message: &str) {
        let message = if message.trim().is_empty() {
            "Notes mode only transcribes. Switch to Assist to ask."
        } else {
            message
        };
        emitter.emit(
            WindowTarget::Overlay,
            "mode-notes",
            json!({ "message": message }),
        );
    }

    fn window_start(&mut self, frame: &crate::frames::WindowStart, emitter: &dyn WindowEmitter) {
        if frame.window != "primary" {
            return;
        }
        if !self.window_turn_views.contains_key(&frame.turn_id) {
            self.turn_order.push_back(frame.turn_id.clone());
        }
        self.window_turn_views
            .insert(frame.turn_id.clone(), frame.view.clone());
        self.evict_excess(&frame.turn_id);
        let tab = tab_for_view(&frame.view);
        // The page selects the tab and shows its placeholder until the first
        // delta (or the final markdown) arrives.
        emitter.emit(
            WindowTarget::Overlay,
            "window-start",
            json!({
                "turnId": frame.turn_id,
                "view": frame.view,
                "tab": tab.as_str(),
                "title": frame.title,
            }),
        );
        emitter.reveal(WindowTarget::Overlay);
    }

    /// The view recorded for a turn, if it started with `window.start`.
    fn view_of(&self, turn_id: &str) -> String {
        self.window_turn_views
            .get(turn_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Drop the oldest turn views over [`MAX_TURN_VIEWS`], never the turn that
    /// is currently being shown.
    fn evict_excess(&mut self, in_flight: &str) {
        while self.window_turn_views.len() > MAX_TURN_VIEWS {
            let Some(position) = self.turn_order.iter().position(|id| id != in_flight) else {
                break;
            };
            if let Some(oldest) = self.turn_order.remove(position) {
                self.window_turn_views.remove(&oldest);
            }
        }
    }

    fn remove_turn_view(&mut self, turn_id: &str) {
        self.window_turn_views.remove(turn_id);
        if let Some(position) = self.turn_order.iter().position(|id| id == turn_id) {
            self.turn_order.remove(position);
        }
    }

    fn window_delta(&mut self, frame: &crate::frames::WindowDelta, emitter: &dyn WindowEmitter) {
        if frame.window != "primary" {
            return;
        }
        let view = self.view_of(&frame.turn_id);
        // Project answers are rendered by the backend on window.done; their
        // deltas must not stream into the panel.
        if view == "project" {
            return;
        }
        let first = self.last_stream_turn_id.as_deref() != Some(frame.turn_id.as_str());
        self.last_stream_turn_id = Some(frame.turn_id.clone());
        let tab = tab_for_view(&view);
        emitter.emit(
            WindowTarget::Overlay,
            "window-delta",
            json!({
                "delta": frame.delta,
                "view": view,
                "tab": tab.as_str(),
                "metadata": {
                    "turnId": frame.turn_id,
                    "action": frame.action,
                    "title": frame.title,
                },
                "first": first,
            }),
        );
        if first {
            emitter.reveal(WindowTarget::Overlay);
        }
    }

    fn window_done(&mut self, frame: &crate::frames::WindowDone, emitter: &dyn WindowEmitter) {
        if frame.window != "primary" {
            return;
        }
        let view = self.view_of(&frame.turn_id);
        self.remove_turn_view(&frame.turn_id);
        self.last_stream_turn_id = None;
        let tab = tab_for_view(&view);
        let payload = with_confidence(
            json!({
                "content": frame.markdown,
                "view": view,
                "tab": tab.as_str(),
                "metadata": { "turnId": frame.turn_id, "title": frame.title },
                "final": true,
            }),
            &frame.confidence,
        );
        emitter.emit(WindowTarget::Overlay, "display-llm-response", payload);
        emitter.reveal(WindowTarget::Overlay);
    }

    fn window_error(&mut self, frame: &crate::frames::WindowError, emitter: &dyn WindowEmitter) {
        if frame.window != "primary" {
            return;
        }
        let view = self.view_of(&frame.turn_id);
        self.remove_turn_view(&frame.turn_id);
        if frame.code == "mode_notes" {
            self.emit_mode_notes(emitter, &frame.message);
            return;
        }
        if frame.code == "nothing_to_undo" || frame.code == "not_a_project" {
            return;
        }
        if frame.code != "cancelled" {
            emitter.emit(
                WindowTarget::All,
                "speech-status",
                json!({ "status": format!("Answer failed: {}", frame.message), "available": true }),
            );
            let tab = tab_for_view(&view);
            emitter.emit(
                WindowTarget::Overlay,
                "display-llm-response",
                json!({
                    "content": format!("**Answer failed**\n\n{}", frame.message),
                    "view": view,
                    "tab": tab.as_str(),
                    "metadata": { "isError": true },
                    "final": true,
                }),
            );
            emitter.reveal(WindowTarget::Overlay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::ServerFrame;

    #[derive(Default)]
    struct RecordingEmitter {
        events: std::sync::Mutex<Vec<(WindowTarget, String, Value)>>,
        reveals: std::sync::Mutex<Vec<WindowTarget>>,
    }

    impl WindowEmitter for RecordingEmitter {
        fn emit(&self, target: WindowTarget, event: &str, payload: Value) {
            self.events
                .lock()
                .unwrap()
                .push((target, event.to_owned(), payload));
        }
        fn reveal(&self, target: WindowTarget) {
            self.reveals.lock().unwrap().push(target);
        }
    }

    impl RecordingEmitter {
        fn events(&self) -> Vec<(WindowTarget, String, Value)> {
            self.events.lock().unwrap().clone()
        }
        fn events_named(&self, name: &str) -> Vec<(WindowTarget, String, Value)> {
            self.events()
                .into_iter()
                .filter(|(_, event, _)| event == name)
                .collect()
        }
        fn reveals(&self) -> Vec<WindowTarget> {
            self.reveals.lock().unwrap().clone()
        }
    }

    fn route(frame: Value, router: &mut FrameRouter, emitter: &RecordingEmitter) {
        router.route(&ServerFrame::from_value(frame), emitter);
    }

    #[test]
    fn views_map_to_the_overlay_tabs() {
        assert_eq!(tab_for_view("workflow"), Tab::Design);
        assert_eq!(tab_for_view("code"), Tab::Code);
        assert_eq!(tab_for_view("project"), Tab::Code);
        assert_eq!(tab_for_view("qa"), Tab::Notes);
        assert_eq!(tab_for_view("mcq"), Tab::Notes);
        assert_eq!(tab_for_view("intro"), Tab::Notes);
        assert_eq!(tab_for_view("story"), Tab::Notes);
        // Unknown or empty views still land somewhere visible.
        assert_eq!(tab_for_view(""), Tab::Notes);
        assert_eq!(tab_for_view("brand-new"), Tab::Notes);
        assert_eq!(tab_for_view(" Workflow "), Tab::Design);

        assert_eq!(Tab::Design.as_str(), "design");
        assert_eq!(Tab::Code.as_str(), "code");
        assert_eq!(Tab::Notes.as_str(), "notes");
    }

    #[test]
    fn window_start_announces_the_view_and_tab() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.start", "window": "primary", "turn_id": "t1",
                   "view": "workflow", "title": "Flow"}),
            &mut router,
            &emitter,
        );
        let events = emitter.events_named("window-start");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, WindowTarget::Overlay);
        assert_eq!(events[0].2["view"], "workflow");
        assert_eq!(events[0].2["tab"], "design");
        assert_eq!(events[0].2["title"], "Flow");
        assert_eq!(emitter.reveals(), vec![WindowTarget::Overlay]);
    }

    #[test]
    fn deltas_and_done_carry_the_view_of_their_turn() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.start", "window": "primary", "turn_id": "t1",
                   "view": "code"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "window.delta", "window": "primary", "turn_id": "t1",
                   "delta": "def f(): pass"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "window.done", "window": "primary", "turn_id": "t1",
                   "markdown": "```python\ndef f(): pass\n```"}),
            &mut router,
            &emitter,
        );

        let delta = &emitter.events_named("window-delta")[0];
        assert_eq!(delta.2["view"], "code");
        assert_eq!(delta.2["tab"], "code");

        let done = &emitter.events_named("display-llm-response")[0];
        assert_eq!(done.2["view"], "code");
        assert_eq!(done.2["tab"], "code");
        assert_eq!(done.2["final"], true);
    }

    #[test]
    fn each_view_lands_in_its_tab() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        for (turn, view, tab) in [
            ("t1", "workflow", "design"),
            ("t2", "code", "code"),
            ("t3", "project", "code"),
            ("t4", "qa", "notes"),
            ("t5", "story", "notes"),
        ] {
            route(
                json!({"type": "window.start", "window": "primary", "turn_id": turn,
                       "view": view}),
                &mut router,
                &emitter,
            );
            route(
                json!({"type": "window.done", "window": "primary", "turn_id": turn,
                       "markdown": "x"}),
                &mut router,
                &emitter,
            );
            let done = emitter
                .events_named("display-llm-response")
                .into_iter()
                .filter(|(_, _, payload)| payload["metadata"]["turnId"] == turn)
                .collect::<Vec<_>>();
            assert_eq!(done.len(), 1, "one final answer per turn");
            assert_eq!(done[0].2["tab"], tab, "view {view} routes to tab {tab}");
        }
    }

    #[test]
    fn primary_window_delta_is_streamed_to_overlay() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.delta", "window": "primary", "turn_id": "t1", "delta": "Hi"}),
            &mut router,
            &emitter,
        );
        let events = emitter.events_named("window-delta");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, WindowTarget::Overlay);
        assert_eq!(events[0].2["delta"], "Hi");
        assert_eq!(events[0].2["first"], true);
        // A delta with no window.start still gets a tab (notes).
        assert_eq!(events[0].2["tab"], "notes");
        assert_eq!(emitter.reveals(), vec![WindowTarget::Overlay]);

        // A second delta of the same turn is not "first" and does not re-reveal.
        route(
            json!({"type": "window.delta", "window": "primary", "turn_id": "t1", "delta": " there"}),
            &mut router,
            &emitter,
        );
        let events = emitter.events_named("window-delta");
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].2["first"], false);
        assert_eq!(emitter.reveals().len(), 1);
    }

    #[test]
    fn secondary_window_is_ignored() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.delta", "window": "secondary", "turn_id": "t1", "delta": "x"}),
            &mut router,
            &emitter,
        );
        assert!(emitter.events().is_empty());
    }

    #[test]
    fn project_view_suppresses_deltas_and_keeps_its_tab() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.start", "window": "primary", "turn_id": "t1", "view": "project"}),
            &mut router,
            &emitter,
        );
        let start = &emitter.events_named("window-start")[0];
        assert_eq!(start.2["tab"], "code");
        assert_eq!(emitter.reveals(), vec![WindowTarget::Overlay]);

        route(
            json!({"type": "window.delta", "window": "primary", "turn_id": "t1", "delta": "x"}),
            &mut router,
            &emitter,
        );
        assert!(emitter.events_named("window-delta").is_empty());
    }

    #[test]
    fn window_done_emits_final_markdown() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.done", "window": "primary", "turn_id": "t1",
                   "markdown": "## Answer"}),
            &mut router,
            &emitter,
        );
        let events = emitter.events_named("display-llm-response");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].2["content"], "## Answer");
        assert_eq!(events[0].2["final"], true);
    }

    #[test]
    fn window_error_codes_are_handled() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.error", "window": "primary", "turn_id": "t1",
                   "code": "nothing_to_undo", "message": "none"}),
            &mut router,
            &emitter,
        );
        assert!(emitter.events().is_empty());

        route(
            json!({"type": "window.error", "window": "primary", "turn_id": "t1",
                   "code": "cancelled", "message": "stop"}),
            &mut router,
            &emitter,
        );
        assert!(emitter.events().is_empty());

        route(
            json!({"type": "window.start", "window": "primary", "turn_id": "t1", "view": "qa"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "window.error", "window": "primary", "turn_id": "t1",
                   "code": "boom", "message": "bad"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("speech-status").len(), 1);
        let events = emitter.events_named("display-llm-response");
        assert_eq!(events.len(), 1);
        assert!(
            events[0].2["content"]
                .as_str()
                .unwrap()
                .contains("Answer failed")
        );
        assert_eq!(events[0].2["tab"], "notes");
    }

    #[test]
    fn window_focus_highlights_node() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.focus", "node": "A"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("llm-focus")[0].2["node"], "A");
        assert!(emitter.reveals().is_empty());
    }

    #[test]
    fn voice_status_broadcasts_and_tracks_recording() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "voice.status", "state": "listening", "message": "Listening"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("recording-started").len(), 1);
        assert_eq!(emitter.events_named("speech-status").len(), 1);

        route(
            json!({"type": "voice.status", "state": "idle", "message": ""}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("recording-stopped").len(), 1);
    }

    #[test]
    fn chat_answer_stream_starts_once_per_turn() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "chat.answer.delta", "turn_id": "t1", "delta": "a"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "chat.answer.delta", "turn_id": "t1", "delta": "b"}),
            &mut router,
            &emitter,
        );
        assert_eq!(
            emitter
                .events_named("transcription-llm-response-start")
                .len(),
            1
        );
        assert_eq!(
            emitter
                .events_named("transcription-llm-response-chunk")
                .len(),
            2
        );

        // The final answer goes to every window; the overlay renders it in Say.
        route(
            json!({"type": "chat.answer.done", "turn_id": "t1", "text": "done"}),
            &mut router,
            &emitter,
        );
        let done = emitter.events_named("transcription-llm-response");
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].0, WindowTarget::All);
        assert_eq!(done[0].2["response"], "done");
    }

    #[test]
    fn confidence_is_forwarded_only_when_the_server_sends_it() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();

        // A confident answer omits the field.
        route(
            json!({"type": "chat.answer.done", "turn_id": "t1", "text": "Sure"}),
            &mut router,
            &emitter,
        );
        let done = &emitter.events_named("transcription-llm-response")[0];
        assert!(done.2.get("confidence").is_none());

        // A low-confidence answer carries it to the page.
        route(
            json!({"type": "chat.answer.done", "turn_id": "t2", "text": "Maybe",
                   "confidence": "low"}),
            &mut router,
            &emitter,
        );
        let done = emitter
            .events_named("transcription-llm-response")
            .into_iter()
            .find(|(_, _, payload)| payload["messageId"] == "t2")
            .expect("second answer");
        assert_eq!(done.2["confidence"], "low");

        // Panel answers carry it as well.
        route(
            json!({"type": "window.done", "window": "primary", "turn_id": "t3",
                   "markdown": "Maybe", "confidence": "low"}),
            &mut router,
            &emitter,
        );
        let panel = &emitter.events_named("display-llm-response")[0];
        assert_eq!(panel.2["confidence"], "low");

        // A typed answer uses the same field.
        route(
            json!({"type": "chat.reply.done", "id": "ask-1", "text": "Maybe",
                   "model": "m", "confidence": "low"}),
            &mut router,
            &emitter,
        );
        let typed = emitter
            .events_named("transcription-llm-response")
            .into_iter()
            .find(|(_, _, payload)| payload["messageId"] == "ask-1")
            .expect("typed answer");
        assert_eq!(typed.2["confidence"], "low");
    }

    #[test]
    fn answer_errors_are_reported_inline() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "chat.answer.error", "turn_id": "t1", "code": "boom",
                   "message": "model timed out"}),
            &mut router,
            &emitter,
        );
        let error = &emitter.events_named("script-error")[0];
        assert_eq!(error.0, WindowTarget::Overlay);
        assert_eq!(error.2["message"], "model timed out");
    }

    #[test]
    fn mode_notes_is_a_toast_not_an_error() {
        // Every frame that can carry the code maps to the same non-error event.
        for frame in [
            json!({"type": "chat.answer.error", "turn_id": "t1", "code": "mode_notes",
                   "message": "Notes mode only transcribes. Switch to Assist to ask."}),
            json!({"type": "chat.reply.error", "id": "ask-1", "code": "mode_notes",
                   "message": "Notes mode only transcribes. Switch to Assist to ask."}),
            json!({"type": "window.error", "window": "primary", "turn_id": "t1",
                   "code": "mode_notes", "message": "Notes mode only transcribes."}),
            json!({"type": "job.error", "id": "shot-1", "code": "mode_notes",
                   "message": "Notes mode only transcribes."}),
            json!({"type": "error", "code": "mode_notes",
                   "message": "Notes mode only transcribes."}),
        ] {
            let mut router = FrameRouter::new();
            let emitter = RecordingEmitter::default();
            route(frame, &mut router, &emitter);

            let toasts = emitter.events_named("mode-notes");
            assert_eq!(toasts.len(), 1, "one switch toast");
            assert_eq!(toasts[0].0, WindowTarget::Overlay);
            // It never looks like a failed answer.
            assert!(emitter.events_named("script-error").is_empty());
            assert!(emitter.events_named("speech-status").is_empty());
            assert!(emitter.events_named("error").is_empty());
            assert!(emitter.events_named("job-error").is_empty());
        }
    }

    #[test]
    fn typed_replies_stream_into_the_say_panel() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "chat.reply.delta", "id": "ask-1", "delta": "Hello "}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "chat.reply.done", "id": "ask-1", "text": "Hello there",
                   "model": "m", "used_fallback": false}),
            &mut router,
            &emitter,
        );
        assert_eq!(
            emitter.events_named("transcription-llm-response-start")[0].2["messageId"],
            "ask-1"
        );
        assert_eq!(
            emitter.events_named("transcription-llm-response-chunk")[0].2["delta"],
            "Hello "
        );
        let done = emitter.events_named("transcription-llm-response");
        assert_eq!(done[0].2["response"], "Hello there");
        assert_eq!(done[0].2["metadata"]["typed"], true);
    }

    #[test]
    fn hello_error_notice_never_opens_settings() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "hello.error", "code": "notice", "message": "accept"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("hello-error").len(), 1);
        assert!(
            emitter.reveals().is_empty(),
            "the overlay card handles the notice"
        );
    }

    #[test]
    fn memory_used_reaches_the_overlay_with_titles_and_dates() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "memory.used", "turn_id": "t1", "count": 2,
                   "titles": ["Weekly sync", "Design review"],
                   "dates": ["2026-12-01", "2026-12-04"]}),
            &mut router,
            &emitter,
        );
        let events = emitter.events_named("memory-used");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, WindowTarget::Overlay);
        assert_eq!(events[0].2["turn_id"], "t1");
        assert_eq!(events[0].2["count"], 2);
        assert_eq!(events[0].2["titles"][0], "Weekly sync");
        assert_eq!(events[0].2["dates"][1], "2026-12-04");
        assert!(emitter.reveals().is_empty());
    }

    #[test]
    fn board_and_coach_frames_reach_the_overlay() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();

        route(
            json!({"type": "board.snapshot",
                   "boards": [{"id": "b1", "title": "URL shortener"}], "active": "b1"}),
            &mut router,
            &emitter,
        );
        let snapshot = &emitter.events_named("board-snapshot")[0];
        assert_eq!(snapshot.0, WindowTarget::Overlay);
        assert_eq!(snapshot.2["active"], "b1");
        assert_eq!(snapshot.2["boards"][0]["title"], "URL shortener");

        route(
            json!({"type": "board.ops", "board": "b1", "turn_id": "t1",
                   "ops": [{"op": "add_block", "id": "api", "order": 1}]}),
            &mut router,
            &emitter,
        );
        let ops = &emitter.events_named("board-ops")[0];
        assert_eq!(ops.2["board"], "b1");
        assert_eq!(ops.2["turn_id"], "t1");
        assert_eq!(ops.2["ops"][0]["op"], "add_block");

        route(
            json!({"type": "board.active", "board": "b2"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("board-active")[0].2["board"], "b2");

        route(
            json!({"type": "coach.note", "id": "n7", "severity": "bug",
                   "title": "Off-by-one", "path": "src/list.py", "line": 58,
                   "markdown": "Fix it.",
                   "code": "for i in range(len(items)):", "lang": "python"}),
            &mut router,
            &emitter,
        );
        let note = &emitter.events_named("coach-note")[0];
        assert_eq!(note.0, WindowTarget::Overlay);
        assert_eq!(note.2["severity"], "bug");
        assert_eq!(note.2["path"], "src/list.py");
        assert_eq!(note.2["line"], 58);
        assert_eq!(note.2["code"], "for i in range(len(items)):");
        assert_eq!(note.2["lang"], "python");

        route(
            json!({"type": "coach.resolved", "id": "n7"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("coach-resolved")[0].2["id"], "n7");

        // A project hint is for the session, not the page.
        route(
            json!({"type": "project.hint", "name": "api-server"}),
            &mut router,
            &emitter,
        );
        assert!(emitter.reveals().is_empty());
    }

    #[test]
    fn panel_frames_reach_the_overlay() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();

        route(
            json!({"type": "panel.clear", "reason": "switch",
                   "archived": {"id": "a3", "title": "URL shortener", "view": "board"}}),
            &mut router,
            &emitter,
        );
        let clear = &emitter.events_named("panel-clear")[0];
        assert_eq!(clear.0, WindowTarget::Overlay);
        assert_eq!(clear.2["reason"], "switch");
        assert_eq!(clear.2["archived"]["id"], "a3");

        route(
            json!({"type": "panel.history", "items": [
                {"id": "a3", "title": "URL shortener", "view": "board"},
                {"id": "a2", "title": "Null checks", "view": "code"}
            ]}),
            &mut router,
            &emitter,
        );
        let history = &emitter.events_named("panel-history")[0];
        assert_eq!(history.0, WindowTarget::Overlay);
        assert_eq!(history.2["items"].as_array().map(Vec::len), Some(2));
        assert!(emitter.reveals().is_empty());
    }

    #[test]
    fn unknown_server_frames_are_ignored() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "future.frame", "turn_id": "t1", "payload": {"x": 1}}),
            &mut router,
            &emitter,
        );
        assert!(emitter.events().is_empty());
        assert!(emitter.reveals().is_empty());
    }

    #[test]
    fn status_and_job_frames_go_to_settings() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "status", "state": "connected", "message": "ok"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "job.delta", "id": "j1", "delta": "half"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "job.error", "id": "j1", "code": "bad", "message": "no"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("status")[0].0, WindowTarget::Settings);
        assert_eq!(
            emitter.events_named("job-delta")[0].0,
            WindowTarget::Settings
        );
        assert_eq!(
            emitter.events_named("job-error")[0].0,
            WindowTarget::Settings
        );
    }

    #[test]
    fn top_level_error_goes_to_all_windows() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "error", "code": "boom", "message": "bad"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("error")[0].0, WindowTarget::All);
    }

    #[test]
    fn transcript_frames_reach_the_overlay() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "transcript.segment", "turn_id": "t1", "text": "hi"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "transcript.partial", "turn_id": "t1", "text": "h"}),
            &mut router,
            &emitter,
        );
        assert_eq!(
            emitter.events_named("transcription-received")[0].0,
            WindowTarget::Overlay
        );
        assert_eq!(
            emitter.events_named("transcript-partial")[0].0,
            WindowTarget::Overlay
        );
    }

    #[test]
    fn dictation_done_rekeys_onto_the_real_turn_id() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "dictation.status", "state": "recording"}),
            &mut router,
            &emitter,
        );
        route(
            json!({"type": "dictation.status", "state": "done", "text": "hello there"}),
            &mut router,
            &emitter,
        );

        let partials = emitter.events_named("transcript-partial");
        assert_eq!(partials.len(), 1);
        let synthetic = partials[0].2["turn_id"].as_str().unwrap().to_owned();
        assert_eq!(synthetic, "dict-1");
        assert_eq!(partials[0].2["text"], "You: hello there");

        // transcript.turn_end with the same text moves the line onto the real
        // backend turn id.
        route(
            json!({"type": "transcript.turn_end", "turn_id": "turn-9", "text": "hello there",
                   "reason": "silence", "ignored": false, "merged": false, "recited": false}),
            &mut router,
            &emitter,
        );
        let partials = emitter.events_named("transcript-partial");
        assert_eq!(partials.len(), 2);
        assert_eq!(partials[1].0, WindowTarget::Overlay);
        assert_eq!(partials[1].2["turn_id"], "turn-9");
        assert_eq!(partials[1].2["text"], "You: hello there");
        assert_ne!(synthetic, "turn-9");
    }

    #[test]
    fn dictation_synthetic_ids_are_deterministic_and_unique() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        for text in ["one", "two"] {
            route(
                json!({"type": "dictation.status", "state": "recording"}),
                &mut router,
                &emitter,
            );
            route(
                json!({"type": "dictation.status", "state": "done", "text": text}),
                &mut router,
                &emitter,
            );
        }
        let partials = emitter.events_named("transcript-partial");
        assert_eq!(partials.len(), 2);
        // A router-local counter, not the wall clock: stable across runs.
        assert_eq!(partials[0].2["turn_id"], "dict-1");
        assert_eq!(partials[1].2["turn_id"], "dict-2");
    }

    #[test]
    fn turn_views_evict_the_actual_oldest_and_keep_the_in_flight() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        for index in 0..=MAX_TURN_VIEWS {
            route(
                json!({"type": "window.start", "window": "primary",
                       "turn_id": format!("t{index}"), "view": "answer"}),
                &mut router,
                &emitter,
            );
        }
        let newest = format!("t{MAX_TURN_VIEWS}");
        assert_eq!(router.window_turn_views.len(), MAX_TURN_VIEWS);
        assert!(
            !router.window_turn_views.contains_key("t0"),
            "the actual oldest turn is evicted"
        );
        assert!(router.window_turn_views.contains_key("t1"), "t1 is kept");
        assert!(
            router.window_turn_views.contains_key(&newest),
            "the in-flight turn is never evicted"
        );

        // Completing a turn drops it from the insertion order too.
        route(
            json!({"type": "window.done", "window": "primary", "turn_id": "t5", "markdown": "x"}),
            &mut router,
            &emitter,
        );
        assert!(!router.window_turn_views.contains_key("t5"));
        assert_eq!(router.turn_order.len(), router.window_turn_views.len());
    }
}
