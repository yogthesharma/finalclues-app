//! End-to-end (headless) test of the replay path: the committed fixture must
//! parse, and every frame must route to the windows without a windowing system.

use std::sync::Mutex;
use std::time::Duration;

use foxai_app::backend::{parse_replay, replay_delays};
use foxai_app::frames::ServerFrame;
use foxai_app::router::{FrameRouter, WindowEmitter, WindowTarget};
use serde_json::Value;

#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<(WindowTarget, String, Value)>>,
    reveals: Mutex<Vec<WindowTarget>>,
}

impl WindowEmitter for Recorder {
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

impl Recorder {
    fn has(&self, event: &str) -> bool {
        self.events
            .lock()
            .unwrap()
            .iter()
            .any(|(_, e, _)| e == event)
    }
    fn payload_of(&self, event: &str) -> Option<Value> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .find(|(_, e, _)| e == event)
            .map(|(_, _, payload)| payload.clone())
    }
}

const FIXTURE: &str = include_str!("fixtures/sample-session.jsonl");

#[test]
fn sample_session_parses_with_timing() {
    let entries = parse_replay(FIXTURE).expect("fixture parses");
    assert_eq!(entries.len(), 12);
    assert_eq!(entries[0].t_ms, Some(0.0));
    assert_eq!(entries[0].frame["type"], "hello.ok");

    let delays = replay_delays(&entries);
    assert_eq!(delays.len(), entries.len());
    assert_eq!(delays[0], Duration::ZERO);
    // Every entry advances time, and the last frame is delayed after the first.
    assert!(delays.iter().map(|d| d.as_millis()).sum::<u128>() > 0);
    assert!(!delays.last().unwrap().is_zero());
}

#[test]
fn sample_session_frames_are_all_recognised() {
    let entries = parse_replay(FIXTURE).expect("fixture parses");
    for entry in &entries {
        let frame = ServerFrame::from_value(entry.frame.clone());
        assert!(
            frame.type_name().is_some(),
            "fixture frame should be recognised: {}",
            entry.frame
        );
    }
}

#[test]
fn sample_session_routes_to_the_expected_windows() {
    let entries = parse_replay(FIXTURE).expect("fixture parses");
    let recorder = Recorder::default();
    let mut router = FrameRouter::new();
    for entry in &entries {
        router.route(&ServerFrame::from_value(entry.frame.clone()), &recorder);
    }

    // The streamed primary answer reached the overlay.
    assert!(recorder.has("window-delta"));
    let done = recorder
        .payload_of("display-llm-response")
        .expect("final answer emitted");
    assert_eq!(done["final"], true);
    assert!(
        done["content"].as_str().unwrap().contains("```mermaid"),
        "final answer should carry a mermaid diagram"
    );

    // The voice answer lifecycle produced a start and a final response.
    assert!(recorder.has("transcription-llm-response-start"));
    assert!(recorder.has("transcription-llm-response"));

    // Transcript and node focus were routed.
    assert!(recorder.has("transcription-received"));
    let focus = recorder.payload_of("llm-focus").expect("focus emitted");
    assert_eq!(focus["node"], "C");

    // The job result and hello.ok went to the settings window.
    let job = recorder.events.lock().unwrap().clone();
    assert!(
        job.iter()
            .any(|(target, event, _)| *target == WindowTarget::Settings && event == "job-result")
    );
    assert!(
        job.iter()
            .any(|(target, event, _)| *target == WindowTarget::Settings && event == "hello-ok")
    );

    // The overlay was revealed for the streamed answer.
    assert!(
        recorder
            .reveals
            .lock()
            .unwrap()
            .contains(&WindowTarget::Overlay)
    );
}
