//! End-to-end (headless) tests of the replay path: the committed fixtures must
//! parse, every frame must route to the windows without a windowing system, and
//! the overlay state (the edge-state cards) must be built from the same frames.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use foxai_app::backend::{AppSink, FrameSink as _, parse_replay, replay_delays};
use foxai_app::frames::ServerFrame;
use foxai_app::overlay::OverlayStore;
use foxai_app::router::{FrameRouter, WindowEmitter, WindowTarget};
use serde_json::{Value, json};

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
    fn payloads_of(&self, event: &str) -> Vec<Value> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e, _)| e == event)
            .map(|(_, _, payload)| payload.clone())
            .collect()
    }
}

const FIXTURE: &str = include_str!("fixtures/sample-session.jsonl");
const SIGNED_OUT_FIXTURE: &str = include_str!("fixtures/signed-out-session.jsonl");
const NOTES_FIXTURE: &str = include_str!("fixtures/notes-session.jsonl");

#[test]
fn sample_session_parses_with_timing() {
    let entries = parse_replay(FIXTURE).expect("fixture parses");
    assert_eq!(entries.len(), 21);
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
fn client_meeting_frames_stay_compatible_with_an_ignoring_server() {
    // `meeting.start` / `meeting.end` are client frames (fox-realtime docs).
    // A server that ignores them must not affect parsing: an echoed or unknown
    // frame falls back to `Other`, exactly like any future frame type.
    for value in [
        json!({"type": "meeting.start", "meeting_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
               "folder_id": null, "title": "Quick", "source_app": "", "mode": "assist",
               "memory": true}),
        json!({"type": "meeting.end", "id": "meeting-1700000000000-0"}),
    ] {
        let frame = ServerFrame::from_value(value);
        assert!(frame.type_name().is_none());
        assert!(matches!(frame, ServerFrame::Other(_)));
    }
}

#[test]
fn sample_session_frames_are_all_recognised() {
    for fixture in [FIXTURE, SIGNED_OUT_FIXTURE, NOTES_FIXTURE] {
        let entries = parse_replay(fixture).expect("fixture parses");
        for entry in &entries {
            let frame = ServerFrame::from_value(entry.frame.clone());
            assert!(
                frame.type_name().is_some(),
                "fixture frame should be recognised: {}",
                entry.frame
            );
        }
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

    // "Heard": four interviewer turns plus one partial.
    assert_eq!(recorder.payloads_of("transcription-received").len(), 4);
    let partial = recorder
        .payload_of("transcript-partial")
        .expect("partial emitted");
    assert!(partial["text"].as_str().unwrap().contains("binary"));

    // "Say": the voice answer streams once and completes once.
    assert!(recorder.has("transcription-llm-response-start"));
    assert_eq!(
        recorder
            .payloads_of("transcription-llm-response-chunk")
            .len(),
        2
    );
    let answer = recorder
        .payload_of("transcription-llm-response")
        .expect("final answer emitted");
    assert!(
        answer["response"].as_str().unwrap().contains("O(log n)"),
        "the spoken answer carries its markdown"
    );

    // The detail area: one answer per tab, each tagged with its tab.
    let starts = recorder.payloads_of("window-start");
    assert_eq!(starts.len(), 3);
    let tabs: Vec<&str> = starts
        .iter()
        .map(|payload| payload["tab"].as_str().unwrap())
        .collect();
    assert_eq!(tabs, vec!["design", "code", "notes"]);

    let finals = recorder.payloads_of("display-llm-response");
    assert_eq!(finals.len(), 3);
    let final_tabs: Vec<&str> = finals
        .iter()
        .map(|payload| payload["tab"].as_str().unwrap())
        .collect();
    assert_eq!(final_tabs, vec!["design", "code", "notes"]);
    assert!(finals.iter().all(|payload| payload["final"] == true));
    assert!(
        finals[0]["content"]
            .as_str()
            .unwrap()
            .contains("```mermaid"),
        "the Design tab carries the flowchart"
    );
    assert!(
        finals[1]["content"].as_str().unwrap().contains("```python"),
        "the Code tab carries the code"
    );

    // The streamed primary answer reached the overlay before the final one.
    assert!(recorder.has("window-delta"));

    // Node focus for the Design tab's diagram.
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

#[test]
fn notes_fixture_keeps_transcript_and_topic_but_answers_become_toasts() {
    let entries = parse_replay(NOTES_FIXTURE).expect("fixture parses");
    let recorder = Recorder::default();
    let mut router = FrameRouter::new();
    for entry in &entries {
        router.route(&ServerFrame::from_value(entry.frame.clone()), &recorder);
    }

    // Transcription and the AI topic work in Notes mode.
    assert_eq!(recorder.payloads_of("transcription-received").len(), 1);
    let topic = recorder.payload_of("topic").expect("topic emitted");
    assert_eq!(topic["title"], "Deployment checklist");
    assert!(recorder.payload_of("transcript-partial").is_some());

    // Every ask attempt becomes the non-error toast, and nothing looks failed.
    assert_eq!(recorder.payloads_of("mode-notes").len(), 5);
    assert!(recorder.payloads_of("script-error").is_empty());
    assert!(recorder.payloads_of("speech-status").is_empty());
    assert!(recorder.payloads_of("error").is_empty());
    assert!(recorder.payloads_of("job-error").is_empty());
    assert!(
        recorder.payloads_of("display-llm-response").is_empty(),
        "no answer panel is filled in Notes mode"
    );
}

#[test]
fn signed_out_fixture_drives_the_sign_in_card_through_the_sink() {
    let entries = parse_replay(SIGNED_OUT_FIXTURE).expect("fixture parses");
    let recorder = Arc::new(Recorder::default());
    // Start signed in: the replay's `hello.error` code `auth` must flip the
    // overlay to the signed-out card.
    let store = Arc::new(OverlayStore::new(true, "me@example.com", "Alt+R", true));
    let sink = AppSink::new(recorder.clone(), Some(Arc::clone(&store)));

    for entry in &entries {
        sink.send(entry.frame.clone());
    }

    let state = store.snapshot();
    assert!(!state.signed_in, "hello.error auth signs the overlay out");
    let card = state.card.expect("a card is shown");
    assert_eq!(
        serde_json::to_value(&card).unwrap()["kind"],
        "signed-out",
        "the signed-out card is shown"
    );
    assert!(store.wants_pointer(), "the Sign in button needs the mouse");

    // The page receives the same state as an event (and would have fetched it
    // with `overlay_state` if it had loaded after the frames).
    let published = recorder
        .payloads_of("overlay-state")
        .into_iter()
        .last()
        .expect("overlay-state published");
    assert_eq!(published["signedIn"], false);
    assert_eq!(published["card"]["kind"], "signed-out");
}
