//! Turns parsed [`ServerFrame`]s into Tauri events for the FinalClues windows.
//!
//! This is the Rust port of the legacy Electron `main/backend-bridge.js`
//! dispatch table: each frame type produces the same window updates the
//! renderers used to receive over Electron IPC. The presentation layer is
//! abstracted behind [`WindowEmitter`] so the routing decisions are unit tested
//! without a windowing system.

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use crate::frames::ServerFrame;
use crate::mapping;

/// A window (or all windows) an event can be delivered to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowTarget {
    /// The answer overlay (`llm-response.html`).
    Overlay,
    /// The diagram window (`diagram.html`).
    Diagram,
    /// The settings window (`settings.html`).
    Settings,
    /// Every open window.
    All,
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
            ServerFrame::WindowStart(frame) => self.window_start(frame, emitter),
            ServerFrame::WindowDelta(frame) => self.window_delta(frame, emitter),
            ServerFrame::WindowDone(frame) => self.window_done(frame, emitter),
            ServerFrame::WindowError(frame) => self.window_error(frame, emitter),
            ServerFrame::WindowFocus(frame) => {
                emitter.emit(
                    WindowTarget::Overlay,
                    "llm-focus",
                    json!({ "node": frame.node }),
                );
            }
            ServerFrame::WindowClose(_) => {
                // Both panels stay open; a backend close request is ignored.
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
                if frame.code == "notice" {
                    // C5: an out-of-date notice opens the settings window on
                    // the notice section so the user can accept it.
                    emitter.reveal(WindowTarget::Settings);
                }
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
                emitter.emit(
                    WindowTarget::Settings,
                    "job-error",
                    serde_json::to_value(frame).unwrap_or(Value::Null),
                );
            }
            ServerFrame::Error(frame) => {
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
        emitter.emit(
            WindowTarget::All,
            "transcription-llm-response",
            json!({
                "response": frame.text,
                "messageId": frame.turn_id,
                "metadata": {
                    "model": frame.model,
                    "usedFallback": frame.used_fallback,
                    "latencyMs": frame.latency_ms,
                },
            }),
        );
    }

    fn answer_error(
        &mut self,
        frame: &crate::frames::ChatAnswerError,
        emitter: &dyn WindowEmitter,
    ) {
        self.voice_answer_started = None;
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
        if frame.view == "project" {
            emitter.emit(WindowTarget::Overlay, "show-loading", json!({}));
            emitter.reveal(WindowTarget::Overlay);
        }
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
        // Project answers are rendered by the backend on window.done; their
        // deltas must not stream into the panel.
        if self
            .window_turn_views
            .get(&frame.turn_id)
            .map(String::as_str)
            == Some("project")
        {
            return;
        }
        let first = self.last_stream_turn_id.as_deref() != Some(frame.turn_id.as_str());
        self.last_stream_turn_id = Some(frame.turn_id.clone());
        emitter.emit(
            WindowTarget::Overlay,
            "window-delta",
            json!({
                "delta": frame.delta,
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
        self.remove_turn_view(&frame.turn_id);
        self.last_stream_turn_id = None;
        emitter.emit(
            WindowTarget::Overlay,
            "display-llm-response",
            json!({
                "content": frame.markdown,
                "metadata": { "turnId": frame.turn_id, "title": frame.title },
                "final": true,
            }),
        );
        emitter.reveal(WindowTarget::Overlay);
    }

    fn window_error(&mut self, frame: &crate::frames::WindowError, emitter: &dyn WindowEmitter) {
        if frame.window != "primary" {
            return;
        }
        self.remove_turn_view(&frame.turn_id);
        if frame.code == "nothing_to_undo" || frame.code == "not_a_project" {
            return;
        }
        if frame.code != "cancelled" {
            emitter.emit(
                WindowTarget::All,
                "speech-status",
                json!({ "status": format!("Answer failed: {}", frame.message), "available": true }),
            );
            emitter.emit(
                WindowTarget::Overlay,
                "display-llm-response",
                json!({
                    "content": format!("**Answer failed**\n\n{}", frame.message),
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
    fn project_view_suppresses_deltas_and_shows_loading() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "window.start", "window": "primary", "turn_id": "t1", "view": "project"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("show-loading").len(), 1);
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
    }

    #[test]
    fn hello_error_notice_reveals_settings() {
        let mut router = FrameRouter::new();
        let emitter = RecordingEmitter::default();
        route(
            json!({"type": "hello.error", "code": "notice", "message": "accept"}),
            &mut router,
            &emitter,
        );
        assert_eq!(emitter.events_named("hello-error").len(), 1);
        assert_eq!(emitter.reveals(), vec![WindowTarget::Settings]);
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
