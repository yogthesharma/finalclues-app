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
use foxai_core::config::{Config, ConfigFile};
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

/// The session's outbound frame bookkeeping.
///
/// It owns the sticky `config.update` / résumé / profile setup, and remembers
/// the `profile.clear`/`workspace.clear` frames that could not be sent while
/// disconnected so they are replayed on reconnect. A later `profile.set` (or a
/// full `workspace.sync`) forgets a pending clear it supersedes for the same
/// id, so a stale clear never deletes the new state.
///
/// Kept free of Tauri types so the send/reconnect ordering is unit tested with
/// a fake [`Backend`].
#[derive(Default)]
pub(crate) struct Outbound {
    last_config_update: Mutex<Option<Value>>,
    last_profiles: Mutex<BTreeMap<String, String>>,
    pending_clears: Mutex<Vec<Value>>,
}

impl Outbound {
    /// Queue `frame`; remember a clear that was dropped while disconnected.
    ///
    /// The backend may still be present while the socket is down (the realtime
    /// client reconnects in place), so `connected` — not the backend — decides
    /// what is dropped and must be replayed.
    fn send(&self, backend: Option<&dyn Backend>, connected: bool, frame: Value) {
        self.supersede(&frame);
        if !connected && is_clear(&frame) {
            self.remember_clear(frame.clone());
        }
        match backend {
            Some(backend) => backend.send_json(frame),
            None => tracing::debug!(frame = %frame, "no connection; dropping outgoing frame"),
        }
    }

    /// Send `config.update` only when it differs from the last one sent.
    fn send_config_update(&self, backend: Option<&dyn Backend>, connected: bool, frame: Value) {
        let mut last = self
            .last_config_update
            .lock()
            .expect("last config update mutex is not poisoned");
        if last.as_ref() == Some(&frame) {
            return;
        }
        *last = Some(frame.clone());
        drop(last);
        self.send(backend, connected, frame);
    }

    /// Send `profile.set` for every configured résumé/profile, clearing removed
    /// or replaced attachments first (C3 clears are per-id).
    fn sync_profiles(&self, backend: Option<&dyn Backend>, connected: bool, config: &Config) {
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
                self.clear_previous(backend, connected, kind, previous.as_deref());
                continue;
            }
            match mapping::load_profile(kind, Path::new(&path)) {
                Ok(frame) => {
                    if let Some(previous) = previous.as_deref()
                        && previous != path
                    {
                        // The old attachment is keyed by its own id; C3 clears
                        // are per-id, so remove it before setting the new file.
                        self.send(
                            backend,
                            connected,
                            mapping::profile_clear_frame(previous, kind),
                        );
                    }
                    self.send(backend, connected, frame);
                    self.last_profiles
                        .lock()
                        .expect("last profiles mutex is not poisoned")
                        .insert(kind.to_owned(), path);
                }
                Err(skip) => {
                    tracing::warn!(kind, path, reason = ?skip, "skipping profile attachment");
                    self.clear_previous(backend, connected, kind, previous.as_deref());
                }
            }
        }
    }

    /// Forget the previous path and clear it upstream when there was one.
    fn clear_previous(
        &self,
        backend: Option<&dyn Backend>,
        connected: bool,
        kind: &str,
        previous: Option<&str>,
    ) {
        if let Some(previous) = previous {
            self.send(
                backend,
                connected,
                mapping::profile_clear_frame(previous, kind),
            );
        }
        self.last_profiles
            .lock()
            .expect("last profiles mutex is not poisoned")
            .remove(kind);
    }

    /// Apply a `Connected` event.
    ///
    /// Clears dropped while offline are replayed even for a resumed session
    /// (the server kept its state). A fresh (non-resumed) session additionally
    /// re-sends the sticky setup. Returns `true` when the workspace must be
    /// re-sent in full on the next scan.
    fn on_connected(
        &self,
        backend: Option<&dyn Backend>,
        resumed: bool,
        config: &Config,
        voice_start: bool,
    ) -> bool {
        self.flush_pending_clears(backend);
        let Some(plan) = resend_setup(resumed, config, voice_start) else {
            return false;
        };
        *self
            .last_config_update
            .lock()
            .expect("last config update mutex is not poisoned") = plan.frames.first().cloned();
        self.last_profiles
            .lock()
            .expect("last profiles mutex is not poisoned")
            .clear();
        for frame in plan.frames {
            self.send(backend, true, frame);
        }
        self.sync_profiles(backend, true, config);
        plan.workspace_full
    }

    /// Replay the clears dropped while disconnected, oldest first.
    fn flush_pending_clears(&self, backend: Option<&dyn Backend>) {
        let Some(backend) = backend else {
            return;
        };
        let pending = std::mem::take(
            &mut *self
                .pending_clears
                .lock()
                .expect("pending clears mutex is not poisoned"),
        );
        for frame in pending {
            backend.send_json(frame);
        }
    }

    /// Remember a clear that could not be sent (deduplicated).
    fn remember_clear(&self, frame: Value) {
        let mut pending = self
            .pending_clears
            .lock()
            .expect("pending clears mutex is not poisoned");
        if !pending.contains(&frame) {
            pending.push(frame);
        }
    }

    /// Forget pending clears that `frame` supersedes for the same id.
    fn supersede(&self, frame: &Value) {
        let Some(frame_type) = frame.get("type").and_then(Value::as_str) else {
            return;
        };
        let mut pending = self
            .pending_clears
            .lock()
            .expect("pending clears mutex is not poisoned");
        match frame_type {
            "profile.set" => {
                let id = frame.get("id");
                let kind = frame.get("kind");
                pending.retain(|clear| {
                    !(clear.get("type").and_then(Value::as_str) == Some("profile.clear")
                        && clear.get("id") == id
                        && clear.get("kind") == kind)
                });
            }
            // A full sync replaces the whole server-side workspace, so any
            // queued `workspace.clear` is stale.
            "workspace.sync" if frame.get("full").and_then(Value::as_bool) == Some(true) => {
                pending.retain(|clear| {
                    clear.get("type").and_then(Value::as_str) != Some("workspace.clear")
                });
            }
            _ => {}
        }
    }
}

/// True for the client frames that turn off a profile or the workspace.
fn is_clear(frame: &Value) -> bool {
    matches!(
        frame.get("type").and_then(Value::as_str),
        Some("profile.clear" | "workspace.clear")
    )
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
    outbound: Outbound,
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
            outbound: Outbound::default(),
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
    ///
    /// A `profile.clear`/`workspace.clear` dropped here is remembered and
    /// replayed on the next [`RealtimeEvent::Connected`] ([`Outbound`]).
    pub fn send_json(&self, frame: Value) {
        self.outbound.send(
            self.current_backend().as_deref(),
            self.is_connected(),
            frame,
        );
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

    /// Show the overlay's "Sign in to start" banner with a button that opens
    /// the settings window on the Account section (C8 §6). The settings window
    /// is focused the first time so the user has a working Sign in button even
    /// when the overlay is click-through.
    pub fn prompt_signed_out(&self) {
        if !self.prompted_login.swap(true, Ordering::AcqRel) {
            windows::show_settings(&self.app);
            self.emitter.emit(
                WindowTarget::Settings,
                "reveal-section",
                serde_json::json!({ "section": "account" }),
            );
        }
        windows::show_overlay(&self.app);
        self.emitter.emit(
            WindowTarget::Overlay,
            "overlay-notice",
            mapping::signed_out_notice(),
        );
        self.emitter
            .emit(WindowTarget::Settings, "signed-out", serde_json::json!({}));
    }

    /// Clear the local account after a sign-out, whether the user pressed Sign
    /// out (which already revoked the device) or fox-realtime closed the
    /// connection with the revoked-device `4401` (C3, C8 §4). The tokens are
    /// deleted without calling revoke, the cached account fields are cleared,
    /// the session stops, and the signed-out state is shown.
    pub fn on_signed_out(&self) {
        if let Err(error) = self.auth.clear_tokens() {
            tracing::warn!(error = %error, "could not delete the stored refresh token");
        }
        self.clear_account_config();
        self.close_connection();
        self.prompt_signed_out();
    }

    /// Clear `account.device_id` / `account.email` in memory and in
    /// `config.toml`, exactly like `finalclues logout`.
    fn clear_account_config(&self) {
        {
            let mut config = self.config.lock().expect("config mutex is not poisoned");
            config.account.device_id.clear();
            config.account.email.clear();
        }
        let result = ConfigFile::load(&self.config_path).and_then(|mut file| {
            file.set_string("account.device_id", "")?;
            file.set_string("account.email", "")?;
            file.save()
        });
        if let Err(error) = result {
            tracing::warn!(error = %error, "could not clear the account from the config");
        }
    }

    /// Stop the live realtime connection, if any. Its supervisor then sees the
    /// account is signed out and shows the sign-in prompt instead of
    /// reconnecting.
    fn close_connection(&self) {
        if let Some(handle) = self
            .realtime
            .lock()
            .expect("realtime mutex is not poisoned")
            .take()
        {
            handle.close();
        }
    }

    /// Apply a configuration change: keep the socket's session setup in step.
    pub fn on_config_changed(&self, config: Config) {
        *self.config.lock().expect("config mutex is not poisoned") = config.clone();
        let frame = mapping::config_update_frame(&config);
        self.send_config_update(frame);
        self.sync_profiles();
    }

    fn send_config_update(&self, frame: Value) {
        self.outbound.send_config_update(
            self.current_backend().as_deref(),
            self.is_connected(),
            frame,
        );
    }

    /// Re-send the configured résumé/profile files.
    ///
    /// [`Outbound`] also clears attachments that were removed or replaced.
    fn sync_profiles(&self) {
        self.outbound.sync_profiles(
            self.current_backend().as_deref(),
            self.is_connected(),
            &self.config(),
        );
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

    /// The resolved `finalclues-audio-tap` helper path.
    fn helper_path(&self) -> PathBuf {
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        let env = std::env::var_os("FOXAI_AUDIO_TAP").map(PathBuf::from);
        mapping::resolve_helper_path(exe_dir.unwrap_or(Path::new(".")), env.as_deref(), |path| {
            path.exists()
        })
        .unwrap_or_else(|| {
            exe_dir
                .unwrap_or(Path::new("."))
                .join("finalclues-audio-tap")
        })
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
                    let backend = self.current_backend();
                    // A fresh server session has no state and gets the sticky
                    // setup re-sent; a resumed one keeps it. Either way, the
                    // clears dropped during the gap are replayed (C3 "Resume
                    // after a dropped connection").
                    if self
                        .outbound
                        .on_connected(backend.as_deref(), resumed, &config, voice_start)
                    {
                        self.request_workspace_full();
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
        match mapping::fatal_action(&reason, &config.account.site_url) {
            FatalAction::OpenSettings { section, message } => {
                let section = match section {
                    SettingsSection::Notice => "notice",
                    SettingsSection::Account => "account",
                };
                self.emitter.emit(
                    WindowTarget::Settings,
                    "fatal",
                    serde_json::json!({ "kind": section, "section": section, "message": message }),
                );
                windows::show_settings(&self.app);
                Outcome::Reconnect
            }
            FatalAction::SignedOut => {
                // C8 §4/§6: the device was revoked elsewhere. There is nothing
                // to refresh; clear it locally and stay signed out.
                self.on_signed_out();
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

/// Login supervision: connect when logged in, show the signed-out prompt
/// otherwise, retrying every 10 seconds until the app exits. A permanent stop
/// (`4409`, `4426`, protocol errors) ends the loop.
pub async fn supervise(session: Arc<Session>) {
    loop {
        if session.auth.is_logged_in() {
            if session.connect_and_run().await == Outcome::Stop {
                tracing::info!("realtime stopped permanently; not reconnecting");
                break;
            }
        } else {
            session.prompt_signed_out();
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
    use foxai_capture::AudioFrame;

    /// Records the frames the session hands to the connection.
    #[derive(Default)]
    struct FakeBackend {
        frames: Mutex<Vec<Value>>,
    }

    impl Backend for FakeBackend {
        fn send_json(&self, frame: Value) {
            self.frames.lock().expect("frames mutex").push(frame);
        }
        fn send_audio(&self, _frame: AudioFrame) {}
        fn close(&self) {}
    }

    impl FakeBackend {
        fn frames(&self) -> Vec<Value> {
            self.frames.lock().expect("frames mutex").clone()
        }
    }

    fn fake_backend() -> (Arc<FakeBackend>, Arc<dyn Backend>) {
        let recorder = Arc::new(FakeBackend::default());
        let backend: Arc<dyn Backend> = recorder.clone();
        (recorder, backend)
    }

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

    #[test]
    fn profile_switch_clears_the_old_id_before_the_new_set() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let first = dir.path().join("first.pdf");
        let second = dir.path().join("second.md");
        std::fs::write(&first, b"first").expect("write");
        std::fs::write(&second, b"second").expect("write");

        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        let mut config = Config::default();
        config.profile.resume_path = first.to_string_lossy().into_owned();
        outbound.sync_profiles(Some(&*backend), true, &config);

        let frames = recorder.frames();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["type"], "profile.set");
        assert_eq!(frames[0]["id"], first.to_string_lossy().as_ref());
        assert_eq!(frames[0]["kind"], "resume");

        // Switching to a different file clears the previous id (C3 clears are
        // per-id) before setting the new one.
        config.profile.resume_path = second.to_string_lossy().into_owned();
        outbound.sync_profiles(Some(&*backend), true, &config);

        let frames = recorder.frames();
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[1]["type"], "profile.clear");
        assert_eq!(frames[1]["id"], first.to_string_lossy().as_ref());
        assert_eq!(frames[1]["kind"], "resume");
        assert_eq!(frames[2]["type"], "profile.set");
        assert_eq!(frames[2]["id"], second.to_string_lossy().as_ref());
        assert_eq!(frames[2]["kind"], "resume");
    }

    #[test]
    fn clear_frames_carry_their_id_and_kind() {
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        // The frames the app sends during the session.
        outbound.send(
            Some(&*backend),
            true,
            mapping::profile_clear_frame("resume-1", "resume"),
        );
        outbound.send(
            Some(&*backend),
            true,
            mapping::workspace_clear_frame("ws-1"),
        );

        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "profile.clear");
        assert_eq!(frames[0]["id"], "resume-1");
        assert_eq!(frames[0]["kind"], "resume");
        assert_eq!(frames[1]["type"], "workspace.clear");
        assert_eq!(frames[1]["id"], "ws-1");
    }

    #[test]
    fn clears_dropped_while_offline_are_replayed_even_on_resume() {
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        // These were dropped while the socket was down.
        outbound.send(
            None,
            false,
            mapping::profile_clear_frame("resume-1", "resume"),
        );
        outbound.send(None, false, mapping::workspace_clear_frame("ws-1"));
        assert!(recorder.frames().is_empty());

        // A resumed session re-sends no setup, but the clears must still go.
        let workspace_full =
            outbound.on_connected(Some(&*backend), true, &Config::default(), false);
        assert!(!workspace_full);

        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "profile.clear");
        assert_eq!(frames[0]["id"], "resume-1");
        assert_eq!(frames[0]["kind"], "resume");
        assert_eq!(frames[1]["type"], "workspace.clear");
        assert_eq!(frames[1]["id"], "ws-1");
    }

    #[test]
    fn clears_issued_while_a_handle_is_present_but_down_are_recorded() {
        // During an in-place reconnect the realtime handle still exists, so the
        // session must use the connection state, not the backend, to decide
        // what was dropped.
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        outbound.send(
            Some(&*backend),
            false,
            mapping::workspace_clear_frame("ws-1"),
        );
        // Forwarded to the handle (which clears its sticky state) and queued.
        assert_eq!(recorder.frames().len(), 1);

        outbound.on_connected(Some(&*backend), true, &Config::default(), false);
        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1]["type"], "workspace.clear");
        assert_eq!(frames[1]["id"], "ws-1");
    }

    #[test]
    fn a_fresh_session_replays_clears_then_the_sticky_setup() {
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        outbound.send(None, false, mapping::workspace_clear_frame("ws-1"));
        let workspace_full =
            outbound.on_connected(Some(&*backend), false, &Config::default(), false);
        assert!(workspace_full);

        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "workspace.clear");
        assert_eq!(frames[0]["id"], "ws-1");
        assert_eq!(frames[1]["type"], "config.update");
    }

    #[test]
    fn a_later_set_supersedes_a_pending_clear() {
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        // Clear then re-set the same profile id while offline: the clear is stale.
        outbound.send(
            None,
            false,
            mapping::profile_clear_frame("me.pdf", "resume"),
        );
        outbound.send(
            None,
            false,
            mapping::profile_set_frame("resume", Path::new("me.pdf"), b"hi").expect("frame"),
        );
        // A workspace clear superseded by a full sync.
        outbound.send(None, false, mapping::workspace_clear_frame("ws-1"));
        outbound.send(
            None,
            false,
            mapping::workspace_sync_frame(
                "dir",
                &foxai_capture::WorkspaceDelta {
                    full: true,
                    ..foxai_capture::WorkspaceDelta::default()
                },
            )
            .expect("frame"),
        );

        outbound.on_connected(Some(&*backend), true, &Config::default(), false);
        assert!(
            recorder.frames().is_empty(),
            "superseded clears are not replayed"
        );
    }
}
