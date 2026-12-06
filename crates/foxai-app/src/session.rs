//! The live session: login supervision, the realtime connection, the sticky
//! session setup (`config.update`, `profile.set`, `workspace.sync`), voice
//! capture and automatic screenshots.
//!
//! The pure wire-format decisions live in [`crate::mapping`]; this module wires
//! them to the connection, the audio/screenshot backends and the windows. The
//! Tauri commands and global shortcuts call the methods here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foxai_capture::{AudioCapture, AudioOptions, WorkspaceScanner, capture_screenshot};
use foxai_core::auth::AuthManager;
use foxai_core::config::Config;
use foxai_realtime::{RealtimeClient, RealtimeConfig, RealtimeEvent, RealtimeHandle};
use serde_json::Value;
use tauri::AppHandle;
use tokio::sync::broadcast::error::RecvError;

use crate::backend::{AppSink, Backend, FrameSink as _};
use crate::frames::{ScreenCapture, ServerFrame};
use crate::mapping::{self, CaptureGate, FatalAction, SettingsSection};
use crate::router::{WindowEmitter, WindowTarget};
use crate::windows;

/// How the supervisor should continue after a session ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Try again (login, notice, plan, limit, protocol, dropped connection).
    Reconnect,
    /// The connection was taken over (`4409`) or the client is too old
    /// (`4426`); do not reconnect.
    Stop,
}

#[derive(Default)]
struct WorkspaceState {
    dir: String,
    scanner: Option<WorkspaceScanner>,
    needs_full: bool,
}

/// Shared application session state, managed by Tauri.
pub struct Session {
    app: AppHandle,
    auth: Arc<AuthManager>,
    emitter: Arc<dyn WindowEmitter>,
    config: Mutex<Config>,
    config_path: PathBuf,
    backend: Mutex<Option<Arc<dyn Backend>>>,
    realtime: Mutex<Option<RealtimeHandle>>,
    capture: Mutex<Option<AudioCapture>>,
    dictation: Mutex<Option<AudioCapture>>,
    workspace: Mutex<WorkspaceState>,
    last_profiles: Mutex<BTreeMap<String, String>>,
    last_config_update: Mutex<Option<Value>>,
    capture_gate: CaptureGate,
    voice_listening: AtomicBool,
    connected: AtomicBool,
    prompted_login: AtomicBool,
    /// Counter for client-frame request ids (`workspace.clear`, …).
    request_seq: AtomicU64,
}

impl Session {
    /// Create the session. `auth` and `emitter` are shared with the rest of
    /// the app.
    pub fn new(
        app: AppHandle,
        auth: Arc<AuthManager>,
        config: Config,
        config_path: PathBuf,
        emitter: Arc<dyn WindowEmitter>,
    ) -> Self {
        Self {
            app,
            auth,
            emitter,
            config: Mutex::new(config),
            config_path,
            backend: Mutex::new(None),
            realtime: Mutex::new(None),
            capture: Mutex::new(None),
            dictation: Mutex::new(None),
            workspace: Mutex::new(WorkspaceState::default()),
            last_profiles: Mutex::new(BTreeMap::new()),
            last_config_update: Mutex::new(None),
            capture_gate: CaptureGate::new(),
            voice_listening: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            prompted_login: AtomicBool::new(false),
            request_seq: AtomicU64::new(0),
        }
    }

    /// A unique request id for the client frames that carry one (C3).
    fn next_request_id(&self, prefix: &str) -> String {
        let seq = self.request_seq.fetch_add(1, Ordering::Relaxed);
        mapping::request_id(prefix, seq)
    }

    /// The auth manager (used by the settings window commands).
    pub fn auth(&self) -> &Arc<AuthManager> {
        &self.auth
    }

    /// True while the realtime connection is up.
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    /// A snapshot of the current configuration.
    pub fn config(&self) -> Config {
        self.config
            .lock()
            .expect("config mutex is not poisoned")
            .clone()
    }

    /// The path of `config.toml`.
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    fn current_backend(&self) -> Option<Arc<dyn Backend>> {
        self.backend
            .lock()
            .expect("backend mutex is not poisoned")
            .clone()
    }

    /// Queue an upstream JSON frame; a no-op (logged) while disconnected.
    pub fn send_json(&self, frame: Value) {
        match self.current_backend() {
            Some(backend) => backend.send_json(frame),
            None => tracing::debug!(frame = %frame, "no connection; dropping outgoing frame"),
        }
    }

    /// Emit a short message the overlay shows as a banner.
    pub fn notice(&self, message: &str) {
        self.emitter.emit(
            WindowTarget::Overlay,
            "overlay-notice",
            serde_json::json!({ "message": message }),
        );
    }

    /// Show the overlay and a message.
    fn notice_and_show(&self, message: &str) {
        windows::show_overlay(&self.app);
        self.notice(message);
    }

    /// The login instruction plus opening the settings window (once per login
    /// prompt; afterwards only the event is refreshed).
    pub fn prompt_login(&self) {
        if !self.prompted_login.swap(true, Ordering::AcqRel) {
            windows::show_settings(&self.app);
        }
        self.emitter.emit(
            WindowTarget::Settings,
            "fatal",
            serde_json::json!({
                "kind": "login",
                "section": "login",
                "message": mapping::LOGIN_INSTRUCTION,
            }),
        );
    }

    /// Apply a configuration change: keep the socket's session setup in step.
    pub fn on_config_changed(&self, config: Config) {
        *self.config.lock().expect("config mutex is not poisoned") = config.clone();
        let frame = mapping::config_update_frame(&config);
        self.send_config_update(frame);
        self.sync_profiles();
    }

    fn send_config_update(&self, frame: Value) {
        let mut last = self
            .last_config_update
            .lock()
            .expect("last config update mutex is not poisoned");
        if last.as_ref() == Some(&frame) {
            return;
        }
        *last = Some(frame.clone());
        drop(last);
        self.send_json(frame);
    }

    /// Re-send the configured résumé/profile files (or clear removed ones).
    fn sync_profiles(&self) {
        let config = self.config();
        let entries = [
            ("resume", config.profile.resume_path.clone()),
            ("profile", config.profile.profile_path.clone()),
        ];
        for (kind, path) in entries {
            let previous = self
                .last_profiles
                .lock()
                .expect("last profiles mutex is not poisoned")
                .get(kind)
                .cloned();
            if path.trim().is_empty() {
                if previous.is_some() {
                    self.send_json(mapping::profile_clear_frame(
                        previous.as_deref().unwrap_or_default(),
                        kind,
                    ));
                    self.last_profiles
                        .lock()
                        .expect("last profiles mutex is not poisoned")
                        .remove(kind);
                }
                continue;
            }
            match mapping::load_profile(kind, Path::new(&path)) {
                Ok(frame) => {
                    self.send_json(frame);
                    self.last_profiles
                        .lock()
                        .expect("last profiles mutex is not poisoned")
                        .insert(kind.to_owned(), path);
                }
                Err(skip) => {
                    tracing::warn!(kind, path, reason = ?skip, "skipping profile attachment");
                    if previous.is_some() {
                        self.send_json(mapping::profile_clear_frame(
                            previous.as_deref().unwrap_or_default(),
                            kind,
                        ));
                        self.last_profiles
                            .lock()
                            .expect("last profiles mutex is not poisoned")
                            .remove(kind);
                    }
                }
            }
        }
    }

    /// Mark the workspace to be re-sent in full on the next scan.
    fn request_workspace_full(&self) {
        self.workspace
            .lock()
            .expect("workspace mutex is not poisoned")
            .needs_full = true;
    }

    /// One workspace scan (called from the 1 Hz blocking thread).
    pub fn scan_workspace(&self) {
        let dir = self.config().project.workspace_dir.trim().to_owned();
        let mut state = self
            .workspace
            .lock()
            .expect("workspace mutex is not poisoned");

        if dir.is_empty() {
            if state.scanner.is_some() || !state.dir.is_empty() {
                let id = self.next_request_id("workspace-clear");
                self.send_json(mapping::workspace_clear_frame(&id));
                state.scanner = None;
                state.dir.clear();
            }
            return;
        }

        let rebuild = state.dir != dir || state.needs_full || state.scanner.is_none();
        if rebuild {
            state.dir = dir.clone();
            state.scanner = Some(WorkspaceScanner::new(&dir));
        }
        state.needs_full = false;

        let Some(scanner) = state.scanner.as_mut() else {
            return;
        };
        match scanner.scan() {
            Ok(delta) => {
                if let Some(frame) = mapping::workspace_sync_frame(&dir, &delta) {
                    self.send_json(frame);
                }
            }
            Err(error) => tracing::warn!(error = %error, dir, "workspace scan failed"),
        }
    }

    /// Toggle listening to the other side of the call.
    pub fn toggle_voice(self: &Arc<Self>) {
        if self.voice_listening.load(Ordering::Acquire) {
            self.stop_voice();
        } else {
            self.start_voice();
        }
    }

    /// Start listening: `voice.start` plus system audio (and mic if configured).
    pub fn start_voice(self: &Arc<Self>) {
        if self.voice_listening.swap(true, Ordering::AcqRel) {
            return;
        }
        self.send_json(mapping::voice_start_frame());
        let config = self.config();
        let options = AudioOptions {
            capture_mic: config.voice.capture_mic,
            helper_path: self.helper_path(),
        };
        match AudioCapture::start(options) {
            Ok(capture) => {
                self.forward_audio(&capture);
                *self.capture.lock().expect("capture mutex is not poisoned") = Some(capture);
            }
            Err(error) => {
                tracing::warn!(error = %error, "could not start system audio capture");
                self.voice_listening.store(false, Ordering::Release);
                self.send_json(mapping::voice_stop_frame());
                self.notice_and_show(&error.to_string());
            }
        }
        windows::set_tray_listening(&self.app, self.voice_listening.load(Ordering::Acquire));
    }

    /// Stop listening: kill the helpers and send `voice.stop`.
    pub fn stop_voice(&self) {
        self.voice_listening.store(false, Ordering::Release);
        self.send_json(mapping::voice_stop_frame());
        if let Some(capture) = self
            .capture
            .lock()
            .expect("capture mutex is not poisoned")
            .take()
        {
            capture.stop();
        }
        windows::set_tray_listening(&self.app, false);
    }

    /// Start or stop dictation (microphone only).
    pub fn toggle_dictation(self: &Arc<Self>) {
        let active = self
            .dictation
            .lock()
            .expect("dictation mutex is not poisoned")
            .is_some();
        if active {
            self.stop_dictation();
        } else {
            self.start_dictation();
        }
    }

    fn start_dictation(self: &Arc<Self>) {
        self.send_json(mapping::dictation_start_frame());
        match AudioCapture::start_dictation(self.helper_path()) {
            Ok(capture) => {
                self.forward_audio(&capture);
                *self
                    .dictation
                    .lock()
                    .expect("dictation mutex is not poisoned") = Some(capture);
            }
            Err(error) => {
                tracing::warn!(error = %error, "could not start dictation capture");
                self.send_json(mapping::dictation_stop_frame());
                self.notice_and_show(&error.to_string());
            }
        }
    }

    fn stop_dictation(&self) {
        self.send_json(mapping::dictation_stop_frame());
        if let Some(capture) = self
            .dictation
            .lock()
            .expect("dictation mutex is not poisoned")
            .take()
        {
            capture.stop();
        }
    }

    /// Forward every captured frame to the connection until the helper stops.
    fn forward_audio(self: &Arc<Self>, capture: &AudioCapture) {
        let mut frames = capture.frames();
        let backend = self.current_backend();
        tauri::async_runtime::spawn(async move {
            while let Some(frame) = frames.recv().await {
                if let Some(backend) = &backend {
                    backend.send_audio(frame);
                }
            }
        });
    }

    /// The resolved `foxai-audio-tap` helper path.
    fn helper_path(&self) -> PathBuf {
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        let env = std::env::var_os("FOXAI_AUDIO_TAP").map(PathBuf::from);
        mapping::resolve_helper_path(exe_dir.unwrap_or(Path::new(".")), env.as_deref(), |path| {
            path.exists()
        })
        .unwrap_or_else(|| exe_dir.unwrap_or(Path::new(".")).join("foxai-audio-tap"))
    }

    /// `session.reset` plus clearing the panels.
    pub fn clear_session(&self) {
        self.send_json(mapping::session_reset_frame());
        self.emitter.emit(
            WindowTarget::Overlay,
            "session-cleared",
            serde_json::json!({}),
        );
    }

    /// `window.undo`.
    pub fn undo(&self) {
        self.send_json(mapping::window_undo_frame());
    }

    /// `window.project_view`.
    pub fn project_view(&self, command: &str) {
        self.send_json(mapping::project_view_frame(command));
    }

    /// Switch to the next programming language and push it to the server.
    pub fn cycle_language(&self) {
        let mut config = self.config();
        let next = mapping::next_language(&config.voice.programming_language);
        config.voice.programming_language = next.clone();
        *self.config.lock().expect("config mutex is not poisoned") = config.clone();

        match foxai_core::config::ConfigFile::load(&self.config_path) {
            Ok(mut file) => {
                if let Err(error) = file.set_string("voice.programming_language", &next) {
                    tracing::warn!(error = %error, "could not persist the programming language");
                } else if let Err(error) = file.save() {
                    tracing::warn!(error = %error, "could not save the config");
                }
            }
            Err(error) => tracing::warn!(error = %error, "could not load the config"),
        }

        self.send_config_update(mapping::config_update_frame(&config));
        tracing::info!(language = next, "programming language changed");
    }

    /// Take a screenshot and send it as a new or continued thread.
    pub fn screenshot(self: &Arc<Self>, continue_thread: bool) {
        let mode = if continue_thread { "continue" } else { "new" };
        self.spawn_capture(mode, None, None);
    }

    /// Capture an error screenshot and send `error.capture`.
    pub fn capture_error(self: &Arc<Self>) {
        if !self.capture_gate.try_begin() {
            tracing::info!("error capture ignored: a capture is already in flight");
            return;
        }
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            match capture_screenshot(foxai_capture::ScreenshotOptions::default()) {
                Ok(shot) => session.send_json(mapping::error_capture_frame(&shot.png)),
                Err(error) => session.notice(&error.to_string()),
            }
            session.capture_gate.finish();
        });
    }

    /// Handle a server `screen.capture` request (automatic screenshot).
    pub fn handle_screen_capture(self: &Arc<Self>, frame: &ScreenCapture) {
        // `frame.answer_only` is deliberately ignored: the backend ignores it by
        // design (contracts/C3-realtime.md and the legacy backend-bridge treat a
        // screenshot as an ordinary new turn).
        if !self.config().voice.auto_screenshot {
            tracing::info!("automatic screenshot ignored: voice.auto_screenshot is off");
            return;
        }
        if self.current_backend().is_none() {
            tracing::info!("automatic screenshot ignored: not connected");
            return;
        }
        let prompt = (!frame.prompt.is_empty()).then(|| frame.prompt.clone());
        let turn_id = (!frame.turn_id.is_empty()).then(|| frame.turn_id.clone());
        self.spawn_capture("new", prompt, turn_id);
    }

    fn spawn_capture(
        self: &Arc<Self>,
        mode: &'static str,
        prompt: Option<String>,
        turn_id: Option<String>,
    ) {
        if !self.capture_gate.try_begin() {
            tracing::info!("screenshot ignored: a capture is already in flight");
            return;
        }
        if self.current_backend().is_none() {
            self.capture_gate.finish();
            tracing::info!("screenshot ignored: not connected");
            return;
        }
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            match capture_screenshot(foxai_capture::ScreenshotOptions::default()) {
                Ok(shot) => {
                    let frame = mapping::screenshot_add_frame(
                        mode,
                        &shot.png,
                        prompt.as_deref(),
                        turn_id.as_deref(),
                    );
                    session.send_json(frame);
                }
                Err(error) => session.notice(&error.to_string()),
            }
            session.capture_gate.finish();
        });
    }

    fn set_connected(&self, connected: bool) {
        self.connected.store(connected, Ordering::Release);
        self.emitter.emit(
            WindowTarget::All,
            "connection-status",
            serde_json::json!({ "state": if connected { "connected" } else { "disconnected" } }),
        );
    }

    /// Open one realtime connection and pump its events until it ends.
    async fn connect_and_run(self: &Arc<Self>) -> Outcome {
        self.prompted_login.store(false, Ordering::Release);

        let config = self.config();
        let realtime_config = RealtimeConfig::new(config.account.realtime_url.clone());
        let handle = RealtimeClient::connect(realtime_config, Arc::clone(&self.auth));
        let backend: Arc<dyn Backend> = Arc::new(handle.clone());
        *self.backend.lock().expect("backend mutex is not poisoned") = Some(Arc::clone(&backend));
        *self
            .realtime
            .lock()
            .expect("realtime mutex is not poisoned") = Some(handle.clone());

        let sink = AppSink::new(Arc::clone(&self.emitter));
        let mut events = handle.events();
        let outcome = loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "realtime events lagged; continuing");
                    continue;
                }
                Err(_) => break Outcome::Reconnect,
            };
            match event {
                RealtimeEvent::Connected { resumed, .. } => {
                    self.set_connected(true);
                    let config = self.config();
                    let voice_start = self.voice_listening.load(Ordering::Acquire);
                    if let Some(plan) = resend_setup(resumed, &config, voice_start) {
                        // A fresh server session has no state: re-send the
                        // session setup (C3 "Resume after a dropped
                        // connection").
                        *self
                            .last_config_update
                            .lock()
                            .expect("last config update mutex is not poisoned") =
                            plan.frames.first().cloned();
                        self.last_profiles
                            .lock()
                            .expect("last profiles mutex is not poisoned")
                            .clear();
                        for frame in plan.frames {
                            self.send_json(frame);
                        }
                        self.sync_profiles();
                        if plan.workspace_full {
                            self.request_workspace_full();
                        }
                    }
                }
                RealtimeEvent::Frame(value) => {
                    if let ServerFrame::ScreenCapture(frame) =
                        ServerFrame::from_value(value.clone())
                    {
                        self.handle_screen_capture(&frame);
                    }
                    sink.send(value);
                }
                RealtimeEvent::Disconnected { .. } => self.set_connected(false),
                RealtimeEvent::Fatal(reason) => break self.on_fatal(reason),
            }
        };

        self.set_connected(false);
        self.stop_voice();
        self.stop_dictation();
        *self.backend.lock().expect("backend mutex is not poisoned") = None;
        *self
            .realtime
            .lock()
            .expect("realtime mutex is not poisoned") = None;
        outcome
    }

    fn on_fatal(&self, reason: foxai_realtime::FatalReason) -> Outcome {
        let config = self.config();
        match mapping::fatal_action(&reason, &config.account.api_base_url) {
            FatalAction::OpenSettings { section, message } => {
                let section = match section {
                    SettingsSection::Notice => "notice",
                    SettingsSection::Login => "login",
                };
                self.emitter.emit(
                    WindowTarget::Settings,
                    "fatal",
                    serde_json::json!({ "kind": section, "section": section, "message": message }),
                );
                windows::show_settings(&self.app);
                Outcome::Reconnect
            }
            FatalAction::Overlay {
                message,
                link,
                stop,
            } => {
                windows::show_overlay(&self.app);
                self.emitter.emit(
                    WindowTarget::Overlay,
                    "overlay-notice",
                    serde_json::json!({ "message": message, "link": link }),
                );
                if stop {
                    Outcome::Stop
                } else {
                    Outcome::Reconnect
                }
            }
        }
    }
}

/// Login supervision: connect when logged in, prompt otherwise, retrying every
/// 10 seconds until the app exits.
pub async fn supervise(session: Arc<Session>) {
    loop {
        if session.auth.is_logged_in() {
            if session.connect_and_run().await == Outcome::Stop {
                tracing::info!("realtime stopped permanently; not reconnecting");
                break;
            }
        } else {
            session.prompt_login();
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// Start the 1 Hz workspace scanner thread.
pub fn spawn_workspace_loop(session: Arc<Session>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if session.is_connected() {
                session.scan_workspace();
            }
        }
    });
}

/// The sticky session setup a new server session must re-send (C3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResendSetup {
    /// Frames sent immediately, in order (`config.update`, then `voice.start`
    /// when listening). Profiles are appended by the session separately.
    pub frames: Vec<Value>,
    /// True when the workspace must be re-sent in full on the next scan.
    pub workspace_full: bool,
}

/// Plan what a connection re-sends. A resumed session kept its server-side
/// state, so nothing is re-sent; a new (non-resumed) session gets the current
/// configuration, a fresh `voice.start` when listening, and a full workspace
/// sync. Extracted so the resend decision is unit tested without a live socket.
pub(crate) fn resend_setup(
    resumed: bool,
    config: &Config,
    voice_start: bool,
) -> Option<ResendSetup> {
    if resumed {
        return None;
    }
    let mut frames = vec![mapping::config_update_frame(config)];
    if voice_start {
        frames.push(mapping::voice_start_frame());
    }
    Some(ResendSetup {
        frames,
        workspace_full: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_resumed_session_resends_the_sticky_setup() {
        let config = Config::default();

        let listening = resend_setup(false, &config, true).expect("setup is re-sent");
        assert_eq!(listening.frames[0]["type"], "config.update");
        assert_eq!(listening.frames[0]["capture_mic"], config.voice.capture_mic);
        assert_eq!(listening.frames[1]["type"], "voice.start");
        assert!(listening.workspace_full);

        // Not listening: config only, but the workspace is still re-sent.
        let quiet = resend_setup(false, &config, false).expect("setup is re-sent");
        assert_eq!(quiet.frames.len(), 1);
        assert_eq!(quiet.frames[0]["type"], "config.update");
        assert!(quiet.workspace_full);
    }

    #[test]
    fn resumed_session_resends_nothing() {
        let config = Config::default();
        assert!(resend_setup(true, &config, true).is_none());
    }
}
