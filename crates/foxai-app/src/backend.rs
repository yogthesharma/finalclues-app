//! The app's two directions of traffic with fox-realtime.
//!
//! Inbound, [`FrameSink`] is the destination for every server frame.
//! [`AppSink`] is the production implementation: it parses the frame and sends
//! it through the [`FrameRouter`](crate::router::FrameRouter).
//! [`DevReplayBackend`] reads a JSON-lines file of recorded frames and feeds
//! them through the same path with their original timing.
//!
//! Outbound, [`Backend`] is the connection the app talks to. It is implemented
//! for [`RealtimeHandle`](foxai_realtime::RealtimeHandle) so the session setup,
//! shortcuts and voice capture send JSON frames and audio through the same
//! trait (and tests can substitute a fake).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foxai_capture::AudioFrame;
use foxai_realtime::RealtimeHandle;
use serde_json::Value;

use crate::frames::ServerFrame;
use crate::overlay::{self, OverlayStore};
use crate::router::{FrameRouter, WindowEmitter};

/// A destination for parsed server frames.
///
/// The realtime event loop parses each server frame and calls
/// [`send`](FrameSink::send) on the app; tests and the replay backend use the
/// same interface.
pub trait FrameSink: Send + Sync {
    /// Deliver one server frame to the app.
    fn send(&self, frame: Value);
}

/// The connection the app sends upstream frames and audio through.
///
/// Implemented by [`RealtimeHandle`]; the routing/session code depends only on
/// this trait so it can be unit tested with a fake.
pub trait Backend: Send + Sync {
    /// Queue a JSON frame to the server.
    fn send_json(&self, frame: Value);
    /// Queue one 32 ms PCM audio frame.
    fn send_audio(&self, frame: AudioFrame);
    /// Stop the connection.
    fn close(&self);
}

impl Backend for RealtimeHandle {
    fn send_json(&self, frame: Value) {
        RealtimeHandle::send_json(self, frame);
    }

    fn send_audio(&self, frame: AudioFrame) {
        RealtimeHandle::send_audio(self, frame);
    }

    fn close(&self) {
        RealtimeHandle::close(self);
    }
}

/// The production inbound sink: parse a frame and route it to the windows.
///
/// With an [`OverlayStore`] the sink also folds every frame into the overlay
/// state (the notice, plan, sign-in and connection cards), which is what makes
/// `--replay` show the same cards as a live session.
pub struct AppSink {
    router: Mutex<FrameRouter>,
    emitter: Arc<dyn WindowEmitter>,
    state: Option<Arc<OverlayStore>>,
    /// The sign-in generation when this sink (one connection attempt) was
    /// created, so a stale auth failure can be recognised.
    generation: u64,
}

impl AppSink {
    /// Create a sink that routes frames through a fresh router.
    pub fn new(emitter: Arc<dyn WindowEmitter>, state: Option<Arc<OverlayStore>>) -> Self {
        let generation = state
            .as_ref()
            .map(|state| state.sign_in_generation())
            .unwrap_or(0);
        Self {
            router: Mutex::new(FrameRouter::new()),
            emitter,
            state,
            generation,
        }
    }
}

impl FrameSink for AppSink {
    fn send(&self, frame: Value) {
        let parsed = ServerFrame::from_value(frame);
        self.router
            .lock()
            .expect("frame router mutex is not poisoned")
            .route(&parsed, self.emitter.as_ref());
        if let ServerFrame::VoiceStatus(voice) = &parsed
            && let Some((engine, live)) = overlay::speech_engine(voice)
        {
            remember_speech_engine(engine, live);
        }
        if let Some(state) = &self.state
            && state.observe_frame_from(&parsed, self.generation).is_some()
        {
            overlay::publish(self.emitter.as_ref(), state);
        }
    }
}

/// Keep the engine where `fclues status` (another process) can read it.
fn remember_speech_engine(engine: &str, live: bool) {
    let note = if live {
        ""
    } else {
        " (slow: words appear after each pause)"
    };
    tracing::info!(engine, live, "speech-to-text engine");
    if let Ok(dir) = foxai_core::paths::data_dir()
        && let Err(error) = std::fs::write(dir.join("speech-engine"), format!("{engine}{note}"))
    {
        tracing::debug!(error = %error, "could not record the speech engine");
    }
}

/// Errors from reading or parsing a replay file.
#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    /// The file could not be read.
    #[error("failed to read {path}: {source}")]
    Read {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A line was not valid JSON.
    #[error("invalid JSON on line {line}: {message}")]
    Parse {
        /// 1-based line number.
        line: usize,
        /// JSON parser message.
        message: String,
    },
    /// A line was valid JSON but not an object.
    #[error("line {line} is not a JSON object")]
    NotObject {
        /// 1-based line number.
        line: usize,
    },
}

/// One recorded frame and the optional time offset it should be replayed at.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayEntry {
    /// The server frame, without the `t_ms` timing field.
    pub frame: Value,
    /// Milliseconds from the start of the session, when the fixture provides it.
    pub t_ms: Option<f64>,
}

/// Parse a JSON-lines replay file. Blank lines and `#` comments are ignored.
pub fn parse_replay(text: &str) -> Result<Vec<ReplayEntry>, ReplayError> {
    let mut entries = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut value: Value = serde_json::from_str(trimmed).map_err(|err| ReplayError::Parse {
            line,
            message: err.to_string(),
        })?;
        let Some(object) = value.as_object_mut() else {
            return Err(ReplayError::NotObject { line });
        };
        let t_ms = object.remove("t_ms").and_then(|value| value.as_f64());
        entries.push(ReplayEntry { frame: value, t_ms });
    }
    Ok(entries)
}

/// Compute the delay before each entry relative to the previous one.
pub fn replay_delays(entries: &[ReplayEntry]) -> Vec<Duration> {
    let mut previous = 0.0f64;
    entries
        .iter()
        .map(|entry| match entry.t_ms {
            Some(t) => {
                let delta = (t - previous).max(0.0);
                previous = t;
                Duration::from_millis(delta.round() as u64)
            }
            None => Duration::ZERO,
        })
        .collect()
}

/// Replays recorded frames from a JSON-lines file through a [`FrameSink`].
pub struct DevReplayBackend {
    target: Arc<dyn FrameSink>,
}

impl DevReplayBackend {
    /// Create a replay source that feeds `target`.
    pub fn new(target: Arc<dyn FrameSink>) -> Self {
        Self { target }
    }

    /// Read `path` and feed every frame, sleeping for the recorded delays.
    /// Returns the number of frames replayed.
    pub fn replay_path(&self, path: &Path) -> Result<usize, ReplayError> {
        let text = std::fs::read_to_string(path).map_err(|source| ReplayError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        self.replay_text(&text)
    }

    /// Feed the frames in `text`, sleeping for the recorded delays.
    pub fn replay_text(&self, text: &str) -> Result<usize, ReplayError> {
        let entries = parse_replay(text)?;
        let delays = replay_delays(&entries);
        let mut replayed = 0;
        for (entry, delay) in entries.into_iter().zip(delays) {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            self.target.send(entry.frame);
            replayed += 1;
        }
        Ok(replayed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::WindowTarget;
    use serde_json::json;

    #[derive(Default)]
    struct BackendRecorder {
        frames: Mutex<Vec<Value>>,
    }

    impl FrameSink for BackendRecorder {
        fn send(&self, frame: Value) {
            self.frames.lock().unwrap().push(frame);
        }
    }

    #[derive(Default)]
    struct FlagEmitter {
        events: Mutex<Vec<String>>,
    }

    impl WindowEmitter for FlagEmitter {
        fn emit(&self, _target: WindowTarget, event: &str, _payload: Value) {
            self.events.lock().unwrap().push(event.to_owned());
        }
    }

    #[test]
    fn parse_replay_handles_timing_comments_and_blank_lines() {
        let text = r##"
            # a comment
            {"t_ms": 0, "type": "transcript.segment", "turn_id": "t1", "text": "hi"}

            {"t_ms": 1200, "type": "window.done", "window": "primary", "turn_id": "t1", "markdown": "# A"}
            {"type": "error", "code": "c", "message": "m"}
        "##;
        let entries = parse_replay(text).expect("parses");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].t_ms, Some(0.0));
        assert_eq!(entries[1].t_ms, Some(1200.0));
        assert_eq!(entries[2].t_ms, None);
        // `t_ms` is stripped from the frame value.
        assert!(entries[0].frame.get("t_ms").is_none());
        assert_eq!(entries[1].frame["markdown"], "# A");
    }

    #[test]
    fn parse_replay_reports_line_errors() {
        let err = parse_replay("{not json}").expect_err("fails");
        assert!(matches!(err, ReplayError::Parse { line: 1, .. }));
        let err = parse_replay("[1,2,3]").expect_err("fails");
        assert!(matches!(err, ReplayError::NotObject { line: 1 }));
    }

    #[test]
    fn replay_delays_are_relative_to_previous_entry() {
        let entries = vec![
            ReplayEntry {
                frame: json!({}),
                t_ms: Some(0.0),
            },
            ReplayEntry {
                frame: json!({}),
                t_ms: Some(500.0),
            },
            ReplayEntry {
                frame: json!({}),
                t_ms: Some(200.0), // out of order: clamps to zero
            },
            ReplayEntry {
                frame: json!({}),
                t_ms: None,
            },
        ];
        let delays = replay_delays(&entries);
        assert_eq!(delays[0], Duration::ZERO);
        assert_eq!(delays[1], Duration::from_millis(500));
        assert_eq!(delays[2], Duration::ZERO);
        assert_eq!(delays[3], Duration::ZERO);
    }

    #[test]
    fn dev_replay_feeds_every_frame_in_order() {
        let recorder = Arc::new(BackendRecorder::default());
        let replay = DevReplayBackend::new(recorder.clone());
        let count = replay
            .replay_text("{\"type\":\"a\"}\n{\"t_ms\":5,\"type\":\"b\"}\n")
            .expect("replays");
        assert_eq!(count, 2);
        let frames = recorder.frames.lock().unwrap().clone();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "a");
        assert_eq!(frames[1]["type"], "b");
    }

    #[test]
    fn app_sink_routes_through_the_router() {
        let emitter = Arc::new(FlagEmitter::default());
        let sink = AppSink::new(emitter.clone(), None);
        sink.send(
            json!({"type": "window.done", "window": "primary", "turn_id": "t1",
                         "markdown": "# A"}),
        );
        sink.send(json!({"type": "transcript.segment", "turn_id": "t1", "text": "hi"}));
        let events = emitter.events.lock().unwrap().clone();
        assert!(events.contains(&"display-llm-response".to_owned()));
        assert!(events.contains(&"transcription-received".to_owned()));
    }

    #[test]
    fn app_sink_publishes_overlay_state_only_when_it_changes() {
        let emitter = Arc::new(FlagEmitter::default());
        let store = Arc::new(OverlayStore::new(true, "me@example.com", "Alt+R", true));
        let sink = AppSink::new(emitter.clone(), Some(Arc::clone(&store)));

        sink.send(json!({"type": "transcript.segment", "turn_id": "t1", "text": "hi"}));
        assert!(
            !emitter
                .events
                .lock()
                .unwrap()
                .contains(&"overlay-state".to_owned()),
            "transcript frames do not change the cards"
        );

        sink.send(json!({"type": "hello.error", "code": "notice", "message": "accept"}));
        let events = emitter.events.lock().unwrap().clone();
        assert_eq!(events.iter().filter(|e| *e == "overlay-state").count(), 1);
        assert!(store.snapshot().notice_pending);
    }
}
