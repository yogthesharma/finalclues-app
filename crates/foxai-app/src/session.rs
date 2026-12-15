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
use std::time::{Duration, Instant};

use foxai_capture::meeting::DetectedCall;
use foxai_capture::permissions::{self, Permission};
use foxai_capture::project_detect::{self, ProjectCandidate};
use foxai_capture::{
    AudioCapture, AudioOptions, WorkspaceScanner, capture_screenshot, capture_thumbnail,
};
use foxai_core::auth::{AuthManager, LoginState};
use foxai_core::config::{Config, ConfigFile};
use foxai_realtime::{RealtimeClient, RealtimeConfig, RealtimeEvent, RealtimeHandle};
use serde_json::Value;
use tauri::AppHandle;
use tokio::sync::broadcast::error::RecvError;

use crate::backend::{AppSink, Backend, FrameSink as _};
use crate::call_suggestions::CallSuggestions;
use crate::cloud::{AuthCloudApi, CloudClient};
use crate::detection::{CALL_PROMPT_TTL_MS, CallWatcher, WatchAction};
use crate::frames::{ScreenCapture, ServerFrame};
use crate::mapping::{self, CaptureGate, MeetingMode, MeetingStart, WorkspaceSource};
use crate::meetings::{AnswerSource, Folder, Meeting, MeetingStore, MeetingsView};
use crate::overlay::{
    self, CallPrompt, CallPromptSource, Card, CardKind, Connection, FatalOutcome, MeetingHeader,
    OverlayStore, Route, ShareNotice, SharePrompt, SharedFolder, SuggestedFolder,
};
use crate::project::ProjectMemory;
use crate::rates::{ModeRates, ModeRatesCache};
use crate::router::{WindowEmitter, WindowTarget};
use crate::silence::{SilenceAction, SilenceWatcher};
use crate::windows;

/// How long a folder meeting waits for its cloud folder before starting
/// without one (the queue reconciles it later).
const FOLDER_CREATE_TIMEOUT: Duration = Duration::from_secs(2);

/// How often the background sync thread pulls server folders and meetings.
const PULL_INTERVAL: Duration = Duration::from_secs(120);
/// Shortest gap between two pulls, however often the UI asks for one.
const PULL_MIN_GAP: Duration = Duration::from_secs(15);
/// How often the sync thread wakes up to flush the queue and check for a pull.
const CLOUD_TICK: Duration = Duration::from_secs(3);

/// What one server pull attempt did, so the sync loop can schedule the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PullAttempt {
    /// Not signed in: nothing was called.
    SignedOut,
    /// The server view was applied (or matched the local one).
    Done,
    /// The pull failed; local data is untouched and the next tick retries.
    Failed,
}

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
    root_name: String,
    source: WorkspaceSource,
    scanner: Option<WorkspaceScanner>,
    needs_full: bool,
    file_count: usize,
}
/// Where a connected project came from (C14 telemetry `project_connected`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectSource {
    /// The frontmost editor window named it.
    Editor,
    /// Remembered for the Series.
    Series,
    /// The server saw it on screen (`project.hint`).
    Screen,
    /// The user picked it (native picker or `config`).
    Manual,
}

impl ConnectSource {
    /// The telemetry `source` value (C14).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Editor => "editor",
            Self::Series => "series",
            Self::Screen => "screen",
            Self::Manual => "manual",
        }
    }
}

/// A folder project detection found for the active meeting.
#[derive(Debug, Clone)]
struct DetectedCandidate {
    path: PathBuf,
    name: String,
    app_name: String,
    source: ConnectSource,
}

/// The code coach's on-device state (C14).
#[derive(Default)]
struct CoachState {
    /// One prompt per folder per meeting.
    prompts: crate::coach::PromptBook,
    /// The on-device screen change detector.
    screen: crate::coach::ScreenWatch,
    /// The `workspace.git` debounce.
    diff: crate::coach::DiffDebounce,
    /// The folder whose git status was last read.
    git_dir: String,
    /// The project the "Connect …?" prompt is offering.
    prompt: Option<DetectedCandidate>,
    /// The project the header chip offers to connect.
    detected: Option<DetectedCandidate>,
    /// The file last sent as `workspace.active_file`.
    active_file: Option<(String, Option<u32>)>,
    /// Owner name of the last frontmost editor (`Cursor`, `PyCharm`, …).
    editor_app: String,
    /// Unix ms of the last code-view activity (C14 §6 "code tab is active").
    code_activity_ms: u64,
}

/// The project tree the Code tab renders (C15 §3).
///
/// It is built from the same file list `workspace.sync` sent, so rendering the
/// tree never rescans the folder or reads another file. `root` is absolute and
/// only ever reaches the local webview; it is never sent upstream or logged.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTree {
    /// True while a folder is shared.
    pub active: bool,
    /// Folder name (never the full path).
    pub name: String,
    /// Absolute folder path, for the editor's Open action.
    pub root: String,
    /// The synced file paths, relative and POSIX.
    pub files: Vec<String>,
    /// Paths that changed after the meeting's baseline scan, most recent first.
    pub changed: Vec<String>,
    /// The file the editor shows, relative to the folder (empty when unknown).
    pub active_file: String,
    /// The caret line the editor title named, 0 when unknown.
    pub active_line: u32,
    /// Editor family for `Open` (`vscode`, `cursor`, `windsurf`, `zed`, `idea`).
    pub editor: String,
}

/// One shared project file's text, for the Code tab's read-only preview
/// (C15 §3).
///
/// The text is the copy the scanner kept from the last `workspace.sync` scan;
/// a file the scanner skipped (a secret, an ignored file, a file over the size
/// limit) has no entry and cannot be read this way.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFileText {
    /// The file's path, relative to the shared folder and POSIX.
    pub path: String,
    /// The file's text, capped at [`PROJECT_PREVIEW_MAX_BYTES`] and
    /// [`PROJECT_PREVIEW_MAX_LINES`].
    pub text: String,
    /// True when the text was cut to the caps above.
    pub truncated: bool,
    /// The highlighter language for the extension (`python`, `rust`, …).
    pub language: String,
}

/// The largest text the preview shows (200 KiB).
pub const PROJECT_PREVIEW_MAX_BYTES: usize = 200 * 1024;
/// The largest number of lines the preview shows.
pub const PROJECT_PREVIEW_MAX_LINES: usize = 4000;

/// The folder shared for the current call (when the manual config is empty).
#[derive(Debug, Clone)]
struct ActiveShare {
    /// Absolute folder path.
    path: String,
    /// Folder name shown in the chip.
    name: String,
    /// How it was chosen.
    source: WorkspaceSource,
    /// The Series (folder id) it belongs to, when the call has one.
    series: Option<String>,
}

/// The candidate the "share this folder" prompt is currently offering.
#[derive(Debug, Clone)]
struct PendingShare {
    path: std::path::PathBuf,
    series: Option<String>,
}

/// The meeting documents plus the meeting currently being recorded.
struct MeetingsState {
    store: MeetingStore,
    active: Option<Meeting>,
    /// Sources from a `memory.used` frame, keyed by turn id, kept until the
    /// answer for that turn arrives (the frame can precede it). In-memory only:
    /// the sources are copied onto the answer so they persist there.
    memory_sources: BTreeMap<String, Vec<AnswerSource>>,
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
        // Every frame has its own id, so compare the settings only.
        if last.as_ref().map(|sent| &sent["config"]) == Some(&frame["config"]) {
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
        meeting: Option<&MeetingStart<'_>>,
    ) -> bool {
        self.flush_pending_clears(backend);
        let Some(plan) = resend_setup(resumed, config, voice_start, meeting) else {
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

/// The error `start_meeting` returns while the first-run cloud notice is up.
pub const MEMORY_NOTICE_ERROR: &str = "memory-notice";

/// The configured default mode for each kind of meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModeDefaults {
    /// Quick (hidden auto folder) meetings.
    pub quick: MeetingMode,
    /// Named Series meetings.
    pub folder: MeetingMode,
}

impl ModeDefaults {
    /// Every meeting is an Assist meeting: live answers plus the transcript and
    /// digest, at one price. The old `[meeting]` mode keys are still read and
    /// kept in the file for older builds, but they no longer change anything.
    pub(crate) fn from_config(_config: &Config) -> Self {
        Self {
            quick: MeetingMode::Assist,
            folder: MeetingMode::Assist,
        }
    }
}

impl Default for ModeDefaults {
    fn default() -> Self {
        Self {
            quick: MeetingMode::Assist,
            folder: MeetingMode::Assist,
        }
    }
}

/// The C9 fields of a meeting start, decided before the meeting is created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MeetingStartPlan {
    /// The server-confirmed starting mode.
    pub mode: MeetingMode,
    /// Per-folder memory (`false` disables all cloud ingest).
    pub memory: bool,
    /// Cloud folder id to send; only for a named folder that is synced.
    pub folder_cloud: Option<String>,
    /// True when the first-run cloud notice must be accepted first.
    pub notice: bool,
}

/// Decide what `meeting.start` says for a meeting in `folder`.
///
/// A quick meeting (`None`, or a hidden auto folder) takes the configured
/// Quick default (Assist unless changed). A named folder takes the configured
/// Series default (Assist unless changed) and its memory switch gates the
/// content: memory off sends `memory: false` (the server stores nothing for the
/// session), so the first-run notice is not required either.
pub(crate) fn plan_meeting_start(
    folder: Option<&Folder>,
    acknowledged: bool,
    defaults: ModeDefaults,
) -> MeetingStartPlan {
    match folder {
        Some(folder) if !folder.auto => MeetingStartPlan {
            mode: defaults.folder,
            memory: folder.memory,
            folder_cloud: folder.cloud_id.clone(),
            notice: folder.memory && !acknowledged,
        },
        Some(_) | None => MeetingStartPlan {
            mode: defaults.quick,
            memory: true,
            folder_cloud: None,
            notice: false,
        },
    }
}

/// What a listen request (`start_voice`) should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListenAction {
    /// A meeting is active: just start listening in it.
    Listen,
    /// Start a quick meeting, which then listens. This is the old immediate
    /// behaviour, the second press on the chooser, and `ask_on_listen` off.
    QuickMeeting,
    /// Ask "series or quick meeting" and start nothing yet.
    Prompt,
}

/// Decide what a listen request does: keep listening in an active meeting,
/// open the chooser, or take the quick path.
///
/// * An active meeting always just starts listening (today's toggle).
/// * With no meeting, `ask_on_listen` off starts a quick meeting at once.
/// * With no meeting and `ask_on_listen` on, the first request shows the
///   chooser; a second one while it is already showing means "quick meeting".
pub(crate) fn listen_action(
    active_meeting: bool,
    prompt_showing: bool,
    ask_on_listen: bool,
) -> ListenAction {
    if active_meeting {
        return ListenAction::Listen;
    }
    if !ask_on_listen || prompt_showing {
        return ListenAction::QuickMeeting;
    }
    ListenAction::Prompt
}

/// Shared application session state, managed by Tauri.
pub struct Session {
    app: AppHandle,
    auth: Arc<AuthManager>,
    emitter: Arc<dyn WindowEmitter>,
    /// The overlay's cards and status bar.
    overlay: Arc<OverlayStore>,
    config: Mutex<Config>,
    config_path: PathBuf,
    backend: Mutex<Option<Arc<dyn Backend>>>,
    realtime: Mutex<Option<RealtimeHandle>>,
    capture: Mutex<Option<AudioCapture>>,
    dictation: Mutex<Option<AudioCapture>>,
    workspace: Mutex<WorkspaceState>,
    meetings: Mutex<MeetingsState>,
    /// Folder metadata sync to fox-api (C9), retried in the background.
    cloud: Arc<CloudClient>,
    /// Learned "this call app used this folder" suggestions.
    suggestions: CallSuggestions,
    /// Remembered project folder per Series.
    project: ProjectMemory,
    /// The folder shared for the current call, when the manual config is empty.
    share: Mutex<Option<ActiveShare>>,
    /// The code coach's on-device state (C14).
    coach: Mutex<CoachState>,
    /// The candidate the "share this folder" prompt is offering.
    pending_share: Mutex<Option<PendingShare>>,
    /// True once the share prompt was offered (or auto-shared) for this call.
    share_asked: AtomicBool,
    /// One call prompt per detected call (debounce and auto-dismiss).
    call_watch: Mutex<CallWatcher>,
    /// The silence clock for the active meeting (prompt and automatic end).
    silence: Mutex<SilenceWatcher>,
    /// The call currently offered, kept so starting a meeting can learn its
    /// window-title keyword without storing the title anywhere.
    detected_call: Mutex<Option<DetectedCall>>,
    outbound: Outbound,
    capture_gate: CaptureGate,
    /// Per-mode rates for the mode button, reused for five minutes (C7 v3).
    rates: ModeRatesCache,
    voice_listening: AtomicBool,
    connected: AtomicBool,
    /// Set when the UI asked for a server pull; the sync thread clears it.
    pull_requested: AtomicBool,
    /// Wakes the supervisor so a Retry (or a fresh sign-in) reconnects at once
    /// instead of waiting for the next poll.
    retry: tokio::sync::Notify,
    /// Counter for client-frame request ids (`workspace.clear`, …).
    request_seq: AtomicU64,
    /// Screenshots sent during the active meeting, for `meeting_ended`.
    screenshots: AtomicU64,
    /// A share not yet reported to analytics: `Some(confirmed)` until the first
    /// workspace scan has the file count (C11 `project_shared`).
    pending_project_share: Mutex<Option<bool>>,
}

impl Session {
    /// Create the session. `auth`, `emitter` and `overlay` are shared with the
    /// rest of the app.
    pub fn new(
        app: AppHandle,
        auth: Arc<AuthManager>,
        config: Config,
        config_path: PathBuf,
        emitter: Arc<dyn WindowEmitter>,
        overlay: Arc<OverlayStore>,
    ) -> Self {
        let store = MeetingStore::default_dir();
        let cloud_api = Arc::new(AuthCloudApi::new(Arc::clone(&auth)));
        let cloud = Arc::new(CloudClient::new(
            cloud_api,
            store.clone(),
            CloudClient::default_queue_path(),
        ));
        Self {
            app,
            auth,
            emitter,
            overlay,
            config: Mutex::new(config),
            config_path,
            backend: Mutex::new(None),
            realtime: Mutex::new(None),
            capture: Mutex::new(None),
            dictation: Mutex::new(None),
            workspace: Mutex::new(WorkspaceState::default()),
            meetings: Mutex::new(MeetingsState {
                store,
                active: None,
                memory_sources: BTreeMap::new(),
            }),
            cloud,
            suggestions: CallSuggestions::new(CallSuggestions::default_path()),
            project: ProjectMemory::new(ProjectMemory::default_path()),
            share: Mutex::new(None),
            coach: Mutex::new(CoachState::default()),
            pending_share: Mutex::new(None),
            share_asked: AtomicBool::new(false),
            call_watch: Mutex::new(CallWatcher::default()),
            silence: Mutex::new(SilenceWatcher::default()),
            detected_call: Mutex::new(None),
            outbound: Outbound::default(),
            capture_gate: CaptureGate::new(),
            rates: ModeRatesCache::default(),
            voice_listening: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            pull_requested: AtomicBool::new(false),
            retry: tokio::sync::Notify::new(),
            request_seq: AtomicU64::new(0),
            screenshots: AtomicU64::new(0),
            pending_project_share: Mutex::new(None),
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

    /// Per-mode rates for the mode button's tooltip (C7 v3).
    ///
    /// Uses the five-minute cache; any failure (signed out, `404` from an older
    /// server, `401` after a failed refresh, a malformed body) yields the empty
    /// value so the page shows no rate text.
    pub async fn mode_rates(&self) -> ModeRates {
        if let Some(cached) = self.rates.get() {
            return cached;
        }
        if !self.auth.is_logged_in() {
            return ModeRates::default();
        }
        let rates = self.auth.billing_rates().await.ok();
        let view = crate::rates::mode_rates_from(rates.as_ref());
        self.rates.store(view.clone());
        view
    }

    /// Drop the cached rates after a meeting ends or a top-up is detected.
    pub fn invalidate_mode_rates(&self) {
        self.rates.invalidate();
    }

    /// A fresh credits read for the settings account card (C7 v4).
    ///
    /// Unlike [`Self::mode_rates`] this bypasses the five-minute cache so the
    /// card always shows the balance the server has right now. Any failure
    /// (signed out, `404` from an older server, `401`, a malformed body) yields
    /// the empty value so the card falls back to the `account_status` line.
    pub async fn credits_status(&self) -> ModeRates {
        if !self.auth.is_logged_in() {
            return ModeRates::default();
        }
        let rates = self.auth.billing_rates().await.ok();
        crate::rates::mode_rates_from(rates.as_ref())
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

    /// Re-read the stored account and reflect it in the overlay.
    ///
    /// Called by the supervisor on every pass, so a login (or logout) done with
    /// a `fclues` command in a terminal shows up automatically.
    ///
    /// A read error is [`LoginState::Unknown`]: the previous state is kept
    /// (never flipped to signed out) so an unreadable credentials file cannot
    /// flash the sign-in screen.
    pub fn refresh_account(&self) -> LoginState {
        let state = self.auth.login_state();
        let email = self.config().account.email;
        match state {
            LoginState::SignedIn => {
                self.overlay.set_account(true, &email);
            }
            LoginState::SignedOut => {
                self.overlay.set_account(false, "");
            }
            LoginState::Unknown => {
                tracing::warn!("could not read the account; keeping the current sign-in state");
            }
        }
        self.publish_state();
        state
    }

    /// Keep the telemetry identity in step with the current access token
    /// (C11 §2): `sub` → PostHog distinct id and Sentry user; `ua` → the
    /// analytics gate. A token that is merely not cached yet is ignored, so a
    /// refresh in flight never re-enables analytics for an opted-out account.
    pub fn sync_telemetry_identity(&self) {
        match self.auth.login_state() {
            LoginState::SignedIn => {
                if let Some(token) = self.auth.cached_access_token() {
                    crate::telemetry::sync_identity(Some(&token));
                }
            }
            LoginState::SignedOut => crate::telemetry::sync_identity(None),
            LoginState::Unknown => {}
        }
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

    /// The overlay state shared with the page and the commands.
    pub fn overlay(&self) -> &Arc<OverlayStore> {
        &self.overlay
    }

    /// Send the current overlay state to the page.
    pub fn publish_state(&self) {
        overlay::publish(self.emitter.as_ref(), &self.overlay);
    }

    // ── Meetings ──────────────────────────────────────────────────────────

    /// The home route's folders and meetings.
    ///
    /// Reading the list also asks the background sync thread for a pull, so a
    /// folder or meeting added on the website shows up shortly after the home
    /// route is opened (debounced; the request never blocks this call).
    pub fn meetings_view(&self) -> Result<MeetingsView, String> {
        self.request_pull();
        let store = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .store
            .clone();
        store.list().map_err(|error| error.to_string())
    }

    /// Ask the background sync thread to pull fox-api soon (non-blocking).
    pub fn request_pull(&self) {
        self.pull_requested.store(true, Ordering::Release);
    }

    /// Clear a pending pull request; true when there was one.
    fn take_pull_request(&self) -> bool {
        self.pull_requested.swap(false, Ordering::AcqRel)
    }

    /// Reconcile the local store with fox-api (server → app).
    ///
    /// Called from the background sync thread: it must not hold the meetings
    /// lock while fox-api is called, so the active meeting's id is taken first
    /// and only local documents are written afterwards. A failed call leaves
    /// local data untouched and is retried on the next tick.
    fn pull_cloud(&self) -> PullAttempt {
        if !self.auth.is_logged_in() {
            return PullAttempt::SignedOut;
        }
        let active = self.active_meeting_id();
        match self
            .cloud
            .pull(active.as_deref(), crate::meetings::now_millis())
        {
            Ok(outcome) => {
                if outcome.changed {
                    tracing::debug!(
                        imported = outcome.imported,
                        "cloud pull updated local meetings"
                    );
                    self.notify_meetings_changed();
                }
                PullAttempt::Done
            }
            Err(error) => {
                tracing::warn!(error = %error, "cloud pull failed; will retry next tick");
                PullAttempt::Failed
            }
        }
    }

    /// Tell the home route to re-read its folders and meetings.
    fn notify_meetings_changed(&self) {
        self.emitter
            .emit(WindowTarget::All, "meetings-changed", serde_json::json!({}));
    }

    /// True while a meeting is being recorded.
    pub fn has_active_meeting(&self) -> bool {
        self.meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .is_some()
    }

    /// Start a meeting: write the document, clear the server session, send
    /// `meeting.start`, show the live route and start listening. `folder` is a
    /// folder id; `None` starts a quick meeting in its own hidden auto folder.
    /// `source_app` names the detected call app when there was one.
    pub fn start_meeting(
        self: &Arc<Self>,
        title: Option<String>,
        folder: Option<String>,
        source_app: Option<String>,
    ) -> Result<Meeting, String> {
        if self.has_active_meeting() {
            self.end_meeting();
        }
        let now = crate::meetings::now_millis();
        let store = self.store()?;
        let folder = folder.filter(|id| !id.trim().is_empty());
        let acknowledged = self.memory_acknowledged();
        let defaults = ModeDefaults::from_config(&self.config());
        // A meeting started from a detected call is named after the app
        // ("Zoom call") until the user renames it or the AI topic takes over.
        let title = title.filter(|title| !title.trim().is_empty()).or_else(|| {
            source_app
                .as_deref()
                .filter(|app| !app.trim().is_empty())
                .map(call_title)
        });

        // The first-run cloud notice must be accepted before a folder meeting
        // can store anything. Nothing is created until then.
        if let Some(folder_id) = folder.as_deref() {
            let existing = store.folder(folder_id).map_err(|error| error.to_string())?;
            if plan_meeting_start(existing.as_ref(), acknowledged, defaults).notice {
                self.overlay.set_memory_notice(true);
                windows::show_overlay(&self.app);
                self.publish_state();
                return Err(MEMORY_NOTICE_ERROR.to_owned());
            }
        }

        let mut meeting = store
            .create(title.unwrap_or_default(), folder, now)
            .map_err(|error| error.to_string())?;
        let stored_folder = store
            .folder(&meeting.folder)
            .map_err(|error| error.to_string())?;
        let plan = plan_meeting_start(stored_folder.as_ref(), acknowledged, defaults);
        // The created document defaults to Assist; record the configured mode
        // (a named series is Assist by default) before the meeting is shown.
        if meeting.record_mode(plan.mode, now) {
            store.save(&meeting).map_err(|error| error.to_string())?;
        }

        // Learn which folder this app used, so the next detected call can
        // offer "Continue <folder>" first. Quick meetings (auto folders) are
        // not learned.
        self.remember_call_folder(source_app.as_deref(), stored_folder.as_ref(), now);

        // A named folder that has no cloud id yet is reconciled while the
        // meeting starts without `folder_id`; the server then uses an auto
        // folder and a later save-as-folder keeps the history together.
        if let Some(stored_folder) = stored_folder.as_ref()
            && !stored_folder.auto
            && stored_folder.cloud_id.is_none()
        {
            self.cloud
                .enqueue_create(&stored_folder.id, &stored_folder.name);
        }

        let meeting = if plan.memory {
            store
                .mark_cloud_started(&meeting.id)
                .map_err(|error| error.to_string())?
        } else {
            meeting
        };
        {
            let mut state = self
                .meetings
                .lock()
                .expect("meetings mutex is not poisoned");
            state.active = Some(meeting.clone());
            state.memory_sources.clear();
        }

        // Starting a meeting clears the previous server session memory (C3
        // `session.reset`), then `meeting.start` identifies the new cloud
        // meeting before any voice frame.
        self.clear_session();
        let start = MeetingStart {
            meeting_id: meeting.cloud_id.as_deref(),
            folder_id: plan.folder_cloud.as_deref(),
            title: &meeting.title,
            source_app: source_app.as_deref().unwrap_or_default(),
            mode: plan.mode.as_str(),
            memory: plan.memory,
        };
        self.send_json(mapping::meeting_start_frame(&start));
        self.overlay.set_call(None);
        self.overlay
            .set_meeting(Some(meeting_header(&store, &meeting, false)));
        windows::navigate(&self.app, Route::Meeting, None);
        self.publish_state();
        self.start_voice_inner();
        // A new call: forget the previous call's share and offer a folder.
        self.reset_share_for_call();
        self.maybe_offer_share();
        self.screenshots.store(0, Ordering::Release);
        let meeting_type = match stored_folder.as_ref() {
            Some(folder) if !folder.auto => "folder",
            _ => "quick",
        };
        crate::telemetry::track(
            "meeting_started",
            &[
                ("meeting_type", serde_json::json!(meeting_type)),
                ("mode", serde_json::json!(plan.mode.as_str())),
            ],
        );
        // The first meeting ever is an onboarding step (C11 §9.2), sent at
        // most once per install.
        crate::telemetry::track_onboarding_step(crate::telemetry::ONBOARDING_FIRST_MEETING);
        Ok(meeting)
    }

    /// Stop listening, save the meeting, send `meeting.end` and go back home.
    pub fn end_meeting(self: &Arc<Self>) {
        self.stop_voice();
        // Spend has changed; the next meeting should read fresh rates.
        self.invalidate_mode_rates();
        let store = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .store
            .clone();
        let meeting = {
            let mut state = self
                .meetings
                .lock()
                .expect("meetings mutex is not poisoned");
            let meeting = state.active.take();
            state.memory_sources.clear();
            meeting
        };
        if let Some(mut meeting) = meeting {
            meeting.ended = Some(crate::meetings::now_millis());
            if let Err(error) = store.save(&meeting) {
                tracing::warn!(error = %error, "could not save the ended meeting");
            }
            // After `voice.stop`, so the server flushes the last turn first.
            self.send_json(mapping::meeting_end_frame());
            // Buckets only, never titles or text (C11 §4).
            let duration = meeting
                .ended
                .unwrap_or_else(crate::meetings::now_millis)
                .saturating_sub(meeting.created);
            crate::telemetry::track(
                "meeting_ended",
                &[
                    (
                        "duration_bucket",
                        serde_json::json!(foxai_core::telemetry::duration_bucket(duration)),
                    ),
                    (
                        "answers_bucket",
                        serde_json::json!(foxai_core::telemetry::count_bucket(
                            meeting.answers.len() as u64
                        )),
                    ),
                    (
                        "screenshots_bucket",
                        serde_json::json!(foxai_core::telemetry::count_bucket(
                            self.screenshots.load(Ordering::Acquire)
                        )),
                    ),
                ],
            );
        }
        self.overlay.set_meeting(None);
        // A silence prompt belongs to the meeting that just ended.
        self.overlay.set_call(None);
        // A per-call share ends with the call; a manual folder stays shared.
        self.reset_share_for_call();
        windows::navigate(&self.app, Route::Home, None);
        self.publish_state();
    }

    /// Forget the call's share state (the manual config is untouched).
    fn reset_share_for_call(&self) {
        *self.share.lock().expect("share mutex is not poisoned") = None;
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.share_asked.store(false, Ordering::Release);
        self.overlay.set_shared(None);
        self.overlay.set_share_prompt(None);
        self.overlay.set_share_notice(None);
        self.overlay.set_project_prompt(None);
        self.overlay.set_detected_project(None);
        self.reset_coach();
    }

    /// Forget the coach's per-meeting state (prompts, screen reference frame).
    fn reset_coach(&self) {
        let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
        coach.prompts.clear();
        coach.screen.reset();
        coach.diff = crate::coach::DiffDebounce::default();
        coach.git_dir.clear();
        coach.prompt = None;
        coach.detected = None;
        coach.active_file = None;
        coach.code_activity_ms = 0;
    }

    /// Open a saved meeting read-only (the live view, no listening).
    pub fn open_meeting(self: &Arc<Self>, id: &str) -> Result<Meeting, String> {
        if self.has_active_meeting() {
            self.end_meeting();
        }
        let store = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .store
            .clone();
        let meeting = store.load(id).map_err(|error| error.to_string())?;
        self.stop_voice();
        self.overlay
            .set_meeting(Some(meeting_header(&store, &meeting, true)));
        windows::navigate(&self.app, Route::Meeting, None);
        self.publish_state();
        Ok(meeting)
    }

    /// Delete a meeting (ending it first when it is the active one).
    ///
    /// A meeting that streamed to the cloud is also deleted there; one that
    /// only exists locally (memory-off folder) is never sent anywhere.
    pub fn delete_meeting(self: &Arc<Self>, id: &str) -> Result<MeetingsView, String> {
        if self.active_meeting_id().as_deref() == Some(id) {
            self.end_meeting();
        }
        let store = self.store()?;
        let cloud_id = store
            .load(id)
            .ok()
            .filter(|meeting| meeting.cloud_started)
            .and_then(|meeting| meeting.cloud_id);
        store.delete(id).map_err(|error| error.to_string())?;
        if let Some(cloud_id) = cloud_id {
            self.cloud.enqueue_delete_meeting(&cloud_id);
        }
        self.meetings_view()
    }

    /// Rename a meeting.
    pub fn rename_meeting(&self, id: &str, title: &str) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let before = store.load(id).ok().map(|meeting| meeting.title);
        let renamed = store.rename(id, title).map_err(|error| error.to_string())?;
        if let Some(active) = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_mut()
            && active.id == id
        {
            *active = renamed.clone();
        }
        if before.as_deref() != Some(renamed.title.as_str())
            && renamed.cloud_started
            && let Some(cloud_id) = renamed.cloud_id.as_deref()
        {
            self.cloud.enqueue_rename_meeting(cloud_id, &renamed.title);
        }
        self.meetings_view()
    }

    /// Move a meeting into a folder (`None` gives it a hidden auto folder).
    ///
    /// When the meeting streamed to the cloud the move goes to fox-api too. A
    /// folder with no cloud id yet is created first (the queue keeps the order),
    /// so the move op only has to resolve the id when it runs.
    pub fn move_meeting(&self, id: &str, folder: Option<String>) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let moved = store
            .move_to_folder(id, folder)
            .map_err(|error| error.to_string())?;
        if let Some(active) = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_mut()
            && active.id == id
        {
            *active = moved.clone();
        }
        self.refresh_shown_meeting(id);
        if moved.cloud_started
            && let Some(cloud_id) = moved.cloud_id.as_deref()
            && let Ok(Some(folder)) = store.folder(&moved.folder)
        {
            if folder.cloud_id.is_none() {
                // Moving to "no folder" makes a fresh hidden auto folder; the
                // server has no way to create an auto folder, so it becomes a
                // named cloud folder (the same thing "save as folder" does).
                self.cloud.enqueue_create(&folder.id, &folder.name);
            }
            self.cloud.enqueue_move_meeting(cloud_id, &folder.id);
        }
        self.meetings_view()
    }

    /// Create a folder; the cloud copy is created in the background.
    pub fn create_folder(&self, name: &str) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let folders = store
            .create_folder(name)
            .map_err(|error| error.to_string())?;
        let name = name.trim();
        if !name.is_empty()
            && let Some(folder) = folders
                .iter()
                .find(|folder| !folder.auto && folder.name == name && folder.cloud_id.is_none())
        {
            self.cloud.enqueue_create(&folder.id, &folder.name);
        }
        self.meetings_view()
    }

    /// Rename a folder (meetings follow its id, so nothing moves).
    pub fn rename_folder(&self, id: &str, to: &str) -> Result<MeetingsView, String> {
        let store = self.store()?;
        store
            .rename_folder(id, to)
            .map_err(|error| error.to_string())?;
        if let Some(folder) = store.folder(id).map_err(|error| error.to_string())? {
            self.cloud.enqueue_rename(&folder.id, &folder.name);
        }
        self.refresh_active();
        self.refresh_shown_meeting_by_folder(id);
        self.meetings_view()
    }

    /// Delete a folder; its meetings each get a new hidden auto folder.
    pub fn delete_folder(&self, id: &str) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let cloud_id = store
            .folder(id)
            .map_err(|error| error.to_string())?
            .and_then(|folder| folder.cloud_id);
        store.delete_folder(id).map_err(|error| error.to_string())?;
        self.cloud.enqueue_delete(id, cloud_id.as_deref());
        self.refresh_active();
        self.refresh_shown_meeting_by_folder(id);
        self.meetings_view()
    }

    /// Set the per-folder "remember this folder's meetings" switch.
    pub fn set_folder_memory(&self, id: &str, memory: bool) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let folder = store
            .set_folder_memory(id, memory)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("no folder with id `{id}`"))?;
        if folder.cloud_id.is_some() {
            self.cloud.enqueue_memory(&folder.id, memory);
        } else {
            self.cloud.enqueue_create(&folder.id, &folder.name);
        }
        self.meetings_view()
    }

    /// "Save as folder": name the meeting's auto folder and make it visible.
    pub fn save_meeting_as_folder(&self, id: &str, name: &str) -> Result<MeetingsView, String> {
        let store = self.store()?;
        let folder = store
            .save_as_folder(id, name)
            .map_err(|error| error.to_string())?;
        let meeting = store.load(id).map_err(|error| error.to_string())?;
        if meeting.cloud_started && meeting.cloud_id.is_some() {
            // The meeting already streamed into a cloud auto folder: rename
            // that folder so its history stays together.
            self.cloud.enqueue_save_as_folder(
                &folder.id,
                folder.cloud_id.as_deref(),
                meeting.cloud_id.as_deref(),
                &folder.name,
            );
        } else if folder.cloud_id.is_some() {
            self.cloud.enqueue_rename(&folder.id, &folder.name);
        } else {
            self.cloud.enqueue_create(&folder.id, &folder.name);
        }
        self.refresh_active();
        self.refresh_shown_meeting(id);
        self.meetings_view()
    }

    /// True when a folder meeting still needs the first-run cloud notice.
    pub fn memory_notice_required(&self, folder_id: &str) -> bool {
        let folder = self
            .store()
            .and_then(|store| store.folder(folder_id).map_err(|error| error.to_string()))
            .ok()
            .flatten();
        plan_meeting_start(
            folder.as_ref(),
            self.memory_acknowledged(),
            ModeDefaults::from_config(&self.config()),
        )
        .notice
    }

    /// Record the first-run cloud notice acknowledgement in `config.toml`.
    pub fn acknowledge_memory_notice(&self) -> Result<(), String> {
        {
            let mut config = self.config.lock().expect("config mutex is not poisoned");
            config.memory.acknowledged = true;
        }
        match ConfigFile::load(&self.config_path) {
            Ok(mut file) => {
                file.set_bool("memory.acknowledged", true)
                    .map_err(|error| error.to_string())?;
                file.save().map_err(|error| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
        self.overlay.set_memory_notice(false);
        self.publish_state();
        Ok(())
    }

    fn memory_acknowledged(&self) -> bool {
        self.config().memory.acknowledged
    }

    /// Try to create the cloud folder for a folder meeting before it starts.
    ///
    /// The attempt is bounded by [`FOLDER_CREATE_TIMEOUT`]; on failure the
    /// meeting still starts (without a `folder_id`) and the queue reconciles
    /// the folder later.
    pub async fn prepare_folder_cloud(self: &Arc<Self>, folder_id: &str) -> Option<String> {
        let store = self.store().ok()?;
        let folder = store.folder(folder_id).ok().flatten()?;
        if let Some(cloud_id) = folder.cloud_id {
            return Some(cloud_id);
        }
        if folder.auto {
            return None;
        }
        let cloud = Arc::clone(&self.cloud);
        let name = folder.name.clone();
        // Write the id back even if the caller's timeout fires first, so the
        // later queued create sees it and renames instead of duplicating.
        let background_store = store.clone();
        let background_id = folder_id.to_owned();
        let job = tauri::async_runtime::spawn_blocking(move || {
            let result = cloud.create_now(&name);
            if let Ok(cloud_folder) = &result {
                let _ = background_store.set_folder_cloud_id(&background_id, &cloud_folder.id);
            }
            result
        });
        match tokio::time::timeout(FOLDER_CREATE_TIMEOUT, job).await {
            Ok(Ok(Ok(cloud_folder))) => {
                if let Err(error) = store.set_folder_cloud_id(folder_id, &cloud_folder.id) {
                    tracing::warn!(error = %error, "could not store the cloud folder id");
                }
                // The direct create used the server default (memory on); a
                // memory-off folder converges through the queue.
                if !folder.memory {
                    self.cloud.enqueue_memory(folder_id, false);
                }
                Some(cloud_folder.id)
            }
            Ok(Ok(Err(error))) => {
                tracing::warn!(error = %error, folder = %folder.name, "could not create the cloud folder; starting without it");
                self.cloud.enqueue_create(&folder.id, &folder.name);
                None
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "cloud folder create task failed");
                self.cloud.enqueue_create(&folder.id, &folder.name);
                None
            }
            Err(_) => {
                tracing::warn!(
                    seconds = FOLDER_CREATE_TIMEOUT.as_secs(),
                    folder = %folder.name,
                    "cloud folder create timed out; starting without it"
                );
                self.cloud.enqueue_create(&folder.id, &folder.name);
                None
            }
        }
    }

    /// Keep the active meeting's metadata in step with a folder edit.
    fn refresh_active(&self) {
        let Some(id) = self.active_meeting_id() else {
            return;
        };
        let Ok(meeting) = self
            .store()
            .and_then(|store| store.load(&id).map_err(|error| error.to_string()))
        else {
            return;
        };
        if let Some(active) = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_mut()
            && active.id == id
        {
            *active = meeting;
        }
    }

    /// Refresh the overlay's meeting header when `id` is the meeting on screen.
    fn refresh_shown_meeting(&self, id: &str) {
        let Some(header) = self.overlay.snapshot().meeting else {
            return;
        };
        if header.id != id {
            return;
        }
        let Ok(store) = self.store() else {
            return;
        };
        if let Ok(meeting) = store.load(id) {
            self.overlay
                .set_meeting(Some(meeting_header(&store, &meeting, header.read_only)));
            self.publish_state();
        }
    }

    /// Refresh the overlay header when the shown meeting is in `folder_id`
    /// (after a folder rename or delete).
    fn refresh_shown_meeting_by_folder(&self, folder_id: &str) {
        let Some(header) = self.overlay.snapshot().meeting else {
            return;
        };
        if header.folder_id != folder_id {
            return;
        }
        self.refresh_shown_meeting(&header.id);
    }

    fn store(&self) -> Result<MeetingStore, String> {
        Ok(self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .store
            .clone())
    }

    fn active_meeting_id(&self) -> Option<String> {
        self.meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_ref()
            .map(|meeting| meeting.id.clone())
    }

    /// Record a server frame in the active meeting and save it incrementally.
    pub fn observe_meeting_frame(&self, frame: &ServerFrame) {
        if is_speech_frame(frame) {
            self.note_speech(crate::meetings::now_millis());
        }
        if let ServerFrame::WindowStart(start) = frame
            && matches!(
                crate::router::tab_for_view(&start.view),
                crate::router::Tab::Code
            )
        {
            self.note_code_activity();
        }
        if let ServerFrame::MeetingMode(echo) = frame {
            self.apply_mode_echo(MeetingMode::parse(&echo.mode));
            return;
        }
        // The turn whose final answer a `window.done` closes, for the
        // `answer_shown` latency (C11 §4).
        let answered_turn = match frame {
            ServerFrame::WindowDone(done) if done.window == "primary" => Some(done.turn_id.clone()),
            _ => None,
        };
        let before_answers = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_ref()
            .map(|meeting| meeting.answers.len())
            .unwrap_or(0);
        let meeting = {
            let mut state = self
                .meetings
                .lock()
                .expect("meetings mutex is not poisoned");
            let MeetingsState {
                active,
                memory_sources,
                ..
            } = &mut *state;
            match active.as_mut() {
                Some(active) => {
                    let now = crate::meetings::now_millis();
                    if apply_meeting_frame(active, memory_sources, frame, now) {
                        Some(active.clone())
                    } else {
                        None
                    }
                }
                None => None,
            }
        };
        if let Some(meeting) = meeting.as_ref()
            && let Ok(store) = self.store()
            && let Err(error) = store.save(meeting)
        {
            tracing::warn!(error = %error, "could not save the meeting");
        }
        if let Some(meeting) = meeting.as_ref()
            && let Some(turn_id) = answered_turn.as_deref()
            && meeting.answers.len() > before_answers
            && let Some(answer) = meeting.answers.last()
        {
            // Latency is the time from the turn's last partial to the answer.
            let turn_at = meeting
                .transcript
                .iter()
                .find(|turn| turn.turn_id == turn_id)
                .map(|turn| turn.at)
                .unwrap_or(answer.at);
            let latency = answer.at.saturating_sub(turn_at);
            let style = self.config().voice.answer_style;
            crate::telemetry::track(
                "answer_shown",
                &[
                    (
                        "latency_bucket",
                        serde_json::json!(foxai_core::telemetry::latency_bucket(latency)),
                    ),
                    ("answer_style", serde_json::json!(style)),
                ],
            );
        }
    }

    /// Apply the server's authoritative `meeting.mode` echo.
    ///
    /// The requested value is never stored: only the echo changes the local
    /// meeting and the header, so a rejected or altered switch cannot make the
    /// UI claim a mode the server did not accept.
    fn apply_mode_echo(&self, mode: MeetingMode) {
        let changed_meeting = {
            let mut state = self
                .meetings
                .lock()
                .expect("meetings mutex is not poisoned");
            match state.active.as_mut() {
                Some(active) => {
                    let now = crate::meetings::now_millis();
                    if active.record_mode(mode, now) {
                        Some(active.clone())
                    } else {
                        None
                    }
                }
                None => None,
            }
        };
        if let Some(meeting) = changed_meeting
            && let Ok(store) = self.store()
            && let Err(error) = store.save(&meeting)
        {
            tracing::warn!(error = %error, "could not save the meeting mode");
        }
        // The header can exist without an active document in `--replay`.
        if self.overlay.set_meeting_mode(mode).is_some() {
            self.publish_state();
        }
    }

    /// The active meeting's current mode, if a live meeting exists.
    pub fn active_mode(&self) -> Option<MeetingMode> {
        self.meetings
            .lock()
            .expect("meetings mutex is not poisoned")
            .active
            .as_ref()
            .map(|meeting| meeting.mode)
    }

    /// Ask the server to switch the live meeting's mode.
    ///
    /// The local state changes only when the server echoes the new mode; this
    /// returns the requested mode so the page can show a pending state.
    pub fn request_mode(&self, mode: MeetingMode) -> Result<MeetingMode, String> {
        let current = self
            .active_mode()
            .ok_or_else(|| "Start a meeting before switching modes.".to_owned())?;
        if current == mode {
            return Ok(mode);
        }
        if !self.is_connected() {
            return Err("Switch modes once the connection is back.".to_owned());
        }
        let id = self.next_request_id("mode");
        self.send_json(mapping::meeting_mode_frame(mode, &id));
        tracing::info!(mode = mode.as_str(), "requested meeting mode switch");
        Ok(mode)
    }

    /// The old Notes/Assist toggle. There is one mode now, so this only brings
    /// a meeting that is somehow in Notes (an older server default) back to
    /// Assist; it never switches a meeting to Notes.
    pub fn toggle_mode(&self) -> Result<MeetingMode, String> {
        let current = self
            .active_mode()
            .ok_or_else(|| "Start a meeting before switching modes.".to_owned())?;
        if current == MeetingMode::Assist {
            return Ok(current);
        }
        self.request_mode(MeetingMode::Assist)
    }

    /// True while the live meeting should not ask the server for answers.
    pub fn is_notes_mode(&self) -> bool {
        self.active_mode() == Some(MeetingMode::Notes)
    }

    /// Tell the page a Notes-mode action needs Assist (a non-error toast).
    fn notify_notes_mode(&self) {
        self.emitter.emit(
            WindowTarget::Overlay,
            "mode-notes",
            serde_json::json!({
                "message": "Notes mode only transcribes. Switch to Assist to ask.",
            }),
        );
    }

    /// True while any audio helper of this app is capturing (so meeting
    /// detection does not count the app's own microphone use).
    pub fn is_capturing(&self) -> bool {
        self.voice_listening.load(Ordering::Acquire)
            || self
                .dictation
                .lock()
                .expect("dictation mutex is not poisoned")
                .is_some()
    }

    /// Whether meeting detection is enabled in Settings.
    pub fn detect_calls_enabled(&self) -> bool {
        self.config().ui.detect_calls
    }

    /// Whether folder suggestions for detected calls are enabled in Settings.
    pub fn suggest_folders_enabled(&self) -> bool {
        self.config().ui.suggest_folders
    }

    /// Advance the detected-call state machine and show or clear the prompt.
    ///
    /// The prompt is only ever an offer: this method never starts a meeting.
    /// `now` is Unix milliseconds (the detection loop passes the wall clock so
    /// the auto-dismiss can be tested without sleeping).
    pub fn observe_call(&self, detected: Option<DetectedCall>, now: u64) {
        let ended = detected.is_none();
        let action = {
            let mut watch = self
                .call_watch
                .lock()
                .expect("call watcher mutex is not poisoned");
            watch.observe(!ended, now, CALL_PROMPT_TTL_MS)
        };
        match action {
            WatchAction::None => {}
            WatchAction::Prompt => {
                if let Some(detected) = detected {
                    self.show_call_prompt(detected);
                }
            }
            WatchAction::Dismiss => {
                self.overlay.set_call(None);
                self.publish_state();
            }
        }
        if ended {
            *self
                .detected_call
                .lock()
                .expect("detected call mutex is not poisoned") = None;
        }
    }

    /// Offer to start a meeting for a detected call. Never starts anything.
    fn show_call_prompt(&self, detected: DetectedCall) {
        if self.has_active_meeting() {
            return;
        }
        let suggested_folder = self.suggested_folder(&detected);
        let prompt = CallPrompt::new(detected.app, call_title(detected.app), suggested_folder);
        *self
            .detected_call
            .lock()
            .expect("detected call mutex is not poisoned") = Some(detected);
        self.present_call_prompt(prompt);
    }

    /// Show `prompt` as the overlay's call prompt, bringing the window up when
    /// it was hidden. Shared by the detected and manual prompts.
    fn present_call_prompt(&self, prompt: CallPrompt) {
        self.overlay.set_call(Some(prompt));
        // The overlay may be hidden. There is no notification plugin in the
        // app, so bring up the small card window without taking focus.
        if !windows::is_overlay_visible(&self.app) {
            windows::show_overlay(&self.app);
        }
        self.publish_state();
    }

    /// The learned folder for `detected`, when it still exists and is a named
    /// (visible) folder.
    fn suggested_folder(&self, detected: &DetectedCall) -> Option<SuggestedFolder> {
        if !self.suggest_folders_enabled() {
            return None;
        }
        let folder_id = self.suggestions.suggest(detected.app, &detected.title)?;
        let store = self.store().ok()?;
        let folder = store.folder(&folder_id).ok().flatten()?;
        if folder.auto {
            return None;
        }
        Some(SuggestedFolder {
            id: folder.id,
            name: folder.name,
        })
    }

    /// Remember the folder a detected app used, for the next call's prompt.
    fn remember_call_folder(&self, source_app: Option<&str>, folder: Option<&Folder>, now: u64) {
        let Some(app) = source_app.map(str::trim).filter(|app| !app.is_empty()) else {
            return;
        };
        let Some(folder) = folder.filter(|folder| !folder.auto) else {
            return;
        };
        if !self.suggest_folders_enabled() {
            return;
        }
        let title = self
            .detected_call
            .lock()
            .expect("detected call mutex is not poisoned")
            .as_ref()
            .filter(|detected| detected.app.eq_ignore_ascii_case(app))
            .map(|detected| detected.title.clone())
            .unwrap_or_default();
        if let Err(error) = self.suggestions.record(app, &title, &folder.id, now) {
            tracing::warn!(error = %error, "could not save the call folder suggestion");
        }
    }

    /// Dismiss the detected-call prompt for this call (the Dismiss button).
    pub fn dismiss_call(&self) {
        self.call_watch
            .lock()
            .expect("call watcher mutex is not poisoned")
            .dismiss();
        self.overlay.set_call(None);
        self.publish_state();
    }

    /// Record speech activity at `now`, dismissing a visible silence prompt.
    ///
    /// Called for every frame that shows the other side (or the user) speaking,
    /// so the silence clock only advances through an actually quiet meeting.
    pub fn note_speech(&self, now: u64) {
        let was_prompted = self
            .silence
            .lock()
            .expect("silence mutex is not poisoned")
            .speech(now);
        if was_prompted {
            self.clear_silence_prompt();
        }
    }

    /// The user chose "Keep going": restart the silence clock and clear the
    /// prompt.
    pub fn silence_keep_going(&self) {
        self.silence
            .lock()
            .expect("silence mutex is not poisoned")
            .keep_going(crate::meetings::now_millis());
        self.clear_silence_prompt();
    }

    /// Clear the silence prompt when it is the prompt on screen.
    fn clear_silence_prompt(&self) {
        let is_silence = self
            .overlay
            .snapshot()
            .call
            .is_some_and(|call| call.source == CallPromptSource::Silence);
        if is_silence {
            self.overlay.set_call(None);
            self.publish_state();
        }
    }

    /// One silence tick: prompt after the prompt threshold, end after the end
    /// threshold. `now` is Unix milliseconds, injected so the loop is testable.
    pub fn tick_silence(self: &Arc<Self>, now: u64) {
        let config = self.config();
        let active = self.has_active_meeting() && self.voice_listening.load(Ordering::Acquire);
        let action = self
            .silence
            .lock()
            .expect("silence mutex is not poisoned")
            .observe(
                active,
                now,
                minutes_to_ms(config.meeting.silence_prompt_minutes),
                minutes_to_ms(config.meeting.silence_end_minutes),
            );
        match action {
            SilenceAction::None => {}
            SilenceAction::Dismiss => self.clear_silence_prompt(),
            SilenceAction::Prompt => {
                let minutes = minutes_to_ms(config.meeting.silence_prompt_minutes) / 60_000;
                let prompt = CallPrompt::silence(minutes.min(u64::from(u32::MAX)) as u32);
                self.present_call_prompt(prompt);
            }
            SilenceAction::End => {
                let minutes = config.meeting.silence_end_minutes.max(0);
                self.end_meeting();
                self.emitter.emit(
                    WindowTarget::Overlay,
                    "toast",
                    serde_json::json!({
                        "message": format!("Meeting ended after {minutes} minutes of silence"),
                    }),
                );
            }
        }
    }

    /// Ask the supervisor to reconnect now (the overlay's Retry button, or a
    /// device login that just succeeded).
    pub fn request_reconnect(&self) {
        self.retry.notify_one();
    }

    /// Show a card for a failed capture (permission denied, missing helper)
    /// and bring the overlay forward so the user can act on it.
    fn report_capture_card(&self, card: Card) {
        tracing::warn!(kind = ?card.kind, message = %card.message, "capture problem");
        if matches!(card.kind, CardKind::Microphone | CardKind::ScreenRecording) {
            self.overlay.set_permissions(true);
        } else {
            self.overlay.set_capture_card(card);
        }
        windows::show_overlay(&self.app);
        self.publish_state();
    }

    /// Show the overlay's signed-out card (C8 §6).
    ///
    /// The card runs the device flow in the overlay itself, so the settings
    /// window is never opened on the user's behalf; a login done with
    /// `fclues login` in a terminal is picked up by the supervisor. This brings
    /// the overlay up, so it is only for the transition into signed-out (and
    /// explicit user actions), not for every supervisor pass.
    pub fn prompt_signed_out(&self) {
        self.refresh_signed_out();
        windows::show_overlay(&self.app);
    }

    /// Update the signed-out card's state without raising the overlay.
    ///
    /// Used by the supervisor on later passes so a user who hid the overlay is
    /// not fought every 10 seconds.
    fn refresh_signed_out(&self) {
        self.overlay.set_account(false, "");
        self.overlay.set_connection(Connection::Connecting);
        self.publish_state();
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
        self.invalidate_mode_rates();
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
    ///
    /// The folder in effect is the manual `project.workspace_dir` when it is
    /// set, otherwise the folder shared for this call (Series memory or a
    /// detected candidate). The scan is a cheap directory walk on this
    /// dedicated thread, so it never blocks audio.
    pub fn scan_workspace(&self) {
        let effective = self.effective_workspace();
        let mut state = self
            .workspace
            .lock()
            .expect("workspace mutex is not poisoned");

        let Some(effective) = effective else {
            if state.scanner.is_some() || !state.dir.is_empty() {
                let id = self.next_request_id("workspace-clear");
                self.send_json(mapping::workspace_clear_frame(&id));
                state.scanner = None;
                state.dir.clear();
                state.root_name.clear();
                state.file_count = 0;
                self.overlay.set_shared(None);
                self.emitter.emit(
                    WindowTarget::Overlay,
                    "project-files",
                    serde_json::json!({
                        "active": false,
                        "name": "",
                        "root": "",
                        "files": [],
                        "changed": [],
                        "activeFile": "",
                        "activeLine": 0,
                    }),
                );
                self.publish_state();
            }
            return;
        };

        let dir = effective.path.clone();
        let rebuild = state.dir != dir || state.needs_full || state.scanner.is_none();
        if rebuild {
            state.dir = dir.clone();
            state.root_name = effective.name.clone();
            state.source = effective.source;
            state.scanner = Some(WorkspaceScanner::new(&dir));
            // Force the chip to refresh with the new folder's count.
            state.file_count = 0;
        }
        state.needs_full = false;

        let outcome = {
            let Some(scanner) = state.scanner.as_mut() else {
                return;
            };
            match scanner.scan() {
                Ok(delta) => Ok((delta, scanner.file_count())),
                Err(error) => Err(error),
            }
        };

        match outcome {
            Ok((delta, count)) => {
                let count = count as u32;
                let changed = delta.full || !delta.upsert.is_empty() || !delta.delete.is_empty();
                if let Some(frame) =
                    mapping::workspace_sync_frame(&dir, &state.root_name, state.source, &delta)
                {
                    self.send_json(frame);
                }
                if changed {
                    // C15 §3: the Code tab's tree is built from the same list
                    // the sync just sent. Emit it only when the set changed so
                    // an idle meeting does not push 400 paths every second.
                    let files = state
                        .scanner
                        .as_ref()
                        .map(WorkspaceScanner::paths)
                        .unwrap_or_default();
                    let changed_files = state
                        .scanner
                        .as_ref()
                        .map(WorkspaceScanner::changed_paths)
                        .unwrap_or_default();
                    self.emitter.emit(
                        WindowTarget::Overlay,
                        "project-files",
                        serde_json::json!({
                            "active": true,
                            "name": &state.root_name,
                            "root": &dir,
                            "files": files,
                            "changed": changed_files,
                        }),
                    );
                }
                if rebuild {
                    // C14 §3: the git state goes with the first sync of a
                    // folder (connect, resume and folder change).
                    self.send_git_snapshot(&dir);
                }
                if state.file_count != count as usize {
                    state.file_count = count as usize;
                    self.overlay.set_shared(Some(SharedFolder {
                        name: state.root_name.clone(),
                        files: count,
                        source: state.source,
                    }));
                    self.publish_state();
                }
                // Report a fresh share once, now that the file count is known.
                if let Some(confirmed) = self
                    .pending_project_share
                    .lock()
                    .expect("share mutex is not poisoned")
                    .take()
                {
                    crate::telemetry::track(
                        "project_shared",
                        &[
                            ("confirmed", serde_json::json!(confirmed)),
                            (
                                "files_bucket",
                                serde_json::json!(foxai_core::telemetry::count_bucket(u64::from(
                                    count
                                ))),
                            ),
                        ],
                    );
                }
            }
            Err(error) => tracing::warn!(error = %error, dir, "workspace scan failed"),
        }
    }

    /// Send the folder's git state now (`workspace.git`, C14 §3).
    ///
    /// A folder that is not a git repository sends nothing. The debounce is
    /// told the signature so the same state is not re-sent on the next tick.
    fn send_git_snapshot(&self, dir: &str) {
        let Some(snapshot) = crate::git::read_snapshot(Path::new(dir)) else {
            self.coach
                .lock()
                .expect("coach mutex is not poisoned")
                .git_dir = dir.to_owned();
            return;
        };
        // Mark the exact signature the 1 Hz poll compares against, so the
        // send is not repeated two seconds later.
        let signature = crate::git::working_tree_signature(Path::new(dir))
            .unwrap_or_else(|| snapshot.signature());
        {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.git_dir = dir.to_owned();
            coach.diff.mark_sent(signature);
        }
        let id = self.next_request_id("workspace-git");
        self.send_json(mapping::workspace_git_frame(
            &id,
            &snapshot.state.branch,
            &snapshot.state.head,
            &snapshot.state.status,
            &snapshot.diff,
        ));
    }

    /// One 1 Hz coach tick (called from [`spawn_coach_loop`]).
    ///
    /// `detect` is true every fourth tick, so project detection runs every 4 s
    /// (C14 §1) while the screen score runs every second (C14 §6) and git is
    /// polled every second with a 2 s settle debounce (C14 §3).
    pub fn coach_tick(self: &Arc<Self>, detect: bool) {
        if !self.has_active_meeting() || !self.is_connected() {
            return;
        }
        let now = crate::meetings::now_millis();
        self.check_git_change(now);
        let config = self.config();
        if !config.coach.enabled {
            return;
        }
        self.check_screen_change(&config, now);
        if detect {
            self.detect_project(now);
        }
    }

    /// Poll `git status` and send the diff once the tree has settled.
    fn check_git_change(&self, now: u64) {
        let Some(effective) = self.effective_workspace() else {
            return;
        };
        let signature = crate::git::working_tree_signature(Path::new(&effective.path));
        let folder_changed = {
            let coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.git_dir != effective.path
        };
        if folder_changed {
            self.send_git_snapshot(&effective.path);
            return;
        }
        let due = {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach
                .diff
                .observe(signature.as_deref(), now, crate::coach::DIFF_DEBOUNCE_MS)
                .is_some()
        };
        if due {
            self.send_git_snapshot(&effective.path);
        }
    }

    /// Capture a thumbnail and send a coaching screenshot when the screen
    /// changed (C14 §6). The thumbnail itself never leaves the device.
    fn check_screen_change(self: &Arc<Self>, config: &Config, now: u64) {
        // `voice.auto_screenshot` is the master pause switch for every
        // automatic capture; Notes mode captures nothing.
        if !config.voice.auto_screenshot || self.is_notes_mode() {
            return;
        }
        // Without Screen Recording there is nothing to compare; do not spam.
        if matches!(
            foxai_capture::permissions::screen_status(),
            foxai_capture::permissions::Permission::Denied
        ) {
            return;
        }
        let coding = self.workspace_shared() || {
            let coach = self.coach.lock().expect("coach mutex is not poisoned");
            now.saturating_sub(coach.code_activity_ms) < CODE_ACTIVITY_MS
        };
        if !coding {
            return;
        }
        if let Some(app) = project_detect::frontmost_app()
            && config
                .coach
                .excluded_apps
                .iter()
                .any(|excluded| app_matches(excluded, &app))
        {
            return;
        }
        let Ok(thumbnail) = capture_thumbnail() else {
            tracing::debug!("coach: could not capture a thumbnail");
            return;
        };
        let due = {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.screen.observe(&thumbnail.pixels, now, true)
        };
        if due {
            self.spawn_coach_capture();
        }
    }

    /// Send one `auto_coach` screenshot (limited by [`CoachState::screen`]).
    fn spawn_coach_capture(self: &Arc<Self>) {
        if !self.capture_gate.try_begin() {
            return;
        }
        if self.current_backend().is_none() {
            self.capture_gate.finish();
            return;
        }
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            match capture_screenshot(foxai_capture::ScreenshotOptions::default()) {
                Ok(shot) => {
                    let frame = mapping::screenshot_add_frame_with_source(
                        "new",
                        &shot.png,
                        None,
                        None,
                        Some("auto_coach"),
                    );
                    session.send_json(frame);
                    session.screenshots.fetch_add(1, Ordering::Relaxed);
                    crate::telemetry::track(
                        "coach_screen_capture",
                        &[("trigger", serde_json::json!("change"))],
                    );
                }
                Err(error) => {
                    tracing::debug!(error = %error, "coach: automatic capture failed");
                }
            }
            session.capture_gate.finish();
        });
    }

    /// Run project detection once: prompt for a folder not connected, and send
    /// the active file when the editor title names one (C14 §1, §3).
    fn detect_project(&self, now: u64) {
        let Some(window) = project_detect::observe_editor() else {
            return;
        };
        // Record the code activity once an editor is in front, so an active
        // coding view counts even before a folder is connected.
        {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.code_activity_ms = now;
            if !window.app.is_empty() {
                coach.editor_app = window.app.clone();
            }
        }
        self.send_active_file(&window);
        let Some(candidate) = project_detect::resolve_editor_project(&window) else {
            return;
        };
        let name = folder_name(&candidate.path.to_string_lossy());
        self.offer_detected(DetectedCandidate {
            path: candidate.path,
            name,
            app_name: candidate.app_name,
            source: ConnectSource::Editor,
        });
    }

    /// Send `workspace.active_file` when the editor title names a new file.
    fn send_active_file(&self, window: &project_detect::EditorWindow) {
        let Some(file) = window.file.as_deref() else {
            return;
        };
        let path = match self.effective_workspace() {
            Some(share) => relative_to_folder(&share.path, file),
            None => file.replace('\\', "/"),
        };
        let entry = (path.clone(), window.line);
        {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.editor_app = window.app.clone();
            if coach.active_file.as_ref() == Some(&entry) {
                return;
            }
            coach.active_file = Some(entry);
        }
        let id = self.next_request_id("workspace-active");
        self.send_json(mapping::workspace_active_file_frame(
            &id,
            &path,
            window.line,
        ));
        // C15 §3: the project tree marks the editor's active file without
        // waiting for the next scan.
        self.emitter.emit(
            WindowTarget::Overlay,
            "project-active-file",
            serde_json::json!({ "path": path, "line": window.line.unwrap_or(0) }),
        );
    }

    /// Offer to connect a detected folder once per folder per meeting.
    fn offer_detected(&self, candidate: DetectedCandidate) {
        if !self.has_active_meeting() {
            return;
        }
        let path = candidate.path.to_string_lossy().into_owned();
        if let Some(shared) = self.effective_workspace() {
            // The same folder (or one inside it) is already shared.
            if project_detect::folder_contains(Path::new(&shared.path), &candidate.path) {
                return;
            }
            // A folder the user chose manually wins; never offer over it.
            if shared.source == WorkspaceSource::Manual {
                return;
            }
        }
        let Some(meeting_id) = self.active_meeting_id() else {
            return;
        };
        {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            if !coach.prompts.should_prompt(&meeting_id, &path) {
                return;
            }
            coach.detected = Some(candidate.clone());
            coach.prompt = Some(candidate.clone());
        }
        // The older "Share this folder?" card offers the same folder; the
        // coach prompt replaces it so the user never sees two of them.
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.share_asked.store(true, Ordering::Release);
        self.overlay.set_share_prompt(None);
        self.overlay
            .set_detected_project(Some(overlay::DetectedProject {
                name: candidate.name.clone(),
            }));
        self.overlay
            .set_project_prompt(Some(overlay::ProjectPrompt {
                name: candidate.name,
                path: shorten_home(&path),
                app_name: candidate.app_name,
            }));
        self.publish_state();
    }

    /// Accept the coach's "Connect <name>? Read-only." prompt (or the chip).
    pub fn connect_project(&self) {
        let candidate = {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            let candidate = coach.prompt.take().or_else(|| coach.detected.clone());
            if candidate.is_some() {
                coach.detected = None;
            }
            candidate
        };
        let Some(candidate) = candidate else {
            return;
        };
        self.overlay.set_project_prompt(None);
        self.overlay.set_detected_project(None);
        let path = candidate.path.to_string_lossy().into_owned();
        self.share_folder(
            &path,
            WorkspaceSource::Detected,
            self.active_series(),
            true,
            candidate.source,
        );
    }

    /// Decline the coach's prompt for this meeting (the chip stays).
    pub fn dismiss_project(&self) {
        let detected = {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.prompt = None;
            coach.detected.clone()
        };
        self.overlay.set_project_prompt(None);
        self.overlay
            .set_detected_project(detected.map(|candidate| overlay::DetectedProject {
                name: candidate.name,
            }));
        self.publish_state();
    }

    /// Take a `project.hint` from the server into detection (C14 §1 candidate 3).
    pub fn handle_project_hint(&self, hint: &crate::frames::ProjectHint) {
        if !self.has_active_meeting() {
            return;
        }
        let path = hint
            .path
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .or_else(|| {
                // A `path`-less hint may still carry the path in `name`.
                let named = PathBuf::from(hint.name.trim());
                named.is_dir().then_some(named)
            })
            .or_else(|| project_detect::resolve_project_name(&hint.name));
        let Some(path) = path else {
            return;
        };
        let name = if hint.name.trim().is_empty() {
            folder_name(&path.to_string_lossy())
        } else {
            hint.name.trim().to_owned()
        };
        self.offer_detected(DetectedCandidate {
            path,
            name,
            app_name: "Screen".to_owned(),
            source: ConnectSource::Screen,
        });
    }

    /// Note that a code view is on screen, for the screen change detector.
    pub fn note_code_activity(&self) {
        let now = crate::meetings::now_millis();
        self.coach
            .lock()
            .expect("coach mutex is not poisoned")
            .code_activity_ms = now;
    }

    // ── Project sharing ───────────────────────────────────────────────────

    /// The folder currently in effect: the manual config value wins, otherwise
    /// the folder shared for this call.
    fn effective_workspace(&self) -> Option<ActiveShare> {
        let manual = self.config().project.workspace_dir.trim().to_owned();
        if !manual.is_empty() {
            return Some(ActiveShare {
                name: folder_name(&manual),
                path: manual,
                source: WorkspaceSource::Manual,
                series: None,
            });
        }
        self.share
            .lock()
            .expect("share mutex is not poisoned")
            .clone()
    }

    /// Whether a folder is currently shared (manual or for this call).
    pub fn workspace_shared(&self) -> bool {
        self.effective_workspace().is_some()
    }

    /// The effective workspace for the Settings row and the status chip.
    pub fn workspace_status(&self) -> Option<(String, String, WorkspaceSource, u32)> {
        let effective = self.effective_workspace()?;
        let files = self
            .workspace
            .lock()
            .expect("workspace mutex is not poisoned")
            .file_count as u32;
        Some((effective.path, effective.name, effective.source, files))
    }

    /// The project tree the Code tab renders (C15 §3).
    ///
    /// The file list comes from the scanner's last `workspace.sync` scan; this
    /// never walks the folder again. The absolute root is returned so the page
    /// can build the editor's `Open` URL.
    pub fn workspace_tree(&self) -> WorkspaceTree {
        let Some(effective) = self.effective_workspace() else {
            return WorkspaceTree::default();
        };
        let state = self
            .workspace
            .lock()
            .expect("workspace mutex is not poisoned");
        let files = state
            .scanner
            .as_ref()
            .map(WorkspaceScanner::paths)
            .unwrap_or_default();
        let changed = state
            .scanner
            .as_ref()
            .map(WorkspaceScanner::changed_paths)
            .unwrap_or_default();
        drop(state);
        let coach = self.coach.lock().expect("coach mutex is not poisoned");
        let (active_file, active_line) = coach
            .active_file
            .as_ref()
            .map(|(path, line)| (path.clone(), line.unwrap_or(0)))
            .unwrap_or_default();
        WorkspaceTree {
            active: true,
            name: effective.name,
            root: effective.path,
            files,
            changed,
            active_file,
            active_line,
            editor: mapping::editor_kind(&coach.editor_app).to_owned(),
        }
    }

    /// Open a project file in the detected editor at `line` (C15 §3).
    ///
    /// Only a file inside the shared folder can be opened, and only through the
    /// editor's URL scheme: nothing is ever written or executed.
    pub fn open_project_file(&self, path: &str, line: u32) -> Result<(), String> {
        let Some(effective) = self.effective_workspace() else {
            return Err("Connect a project first.".to_owned());
        };
        let relative = project_relative_path(path)?;
        let root = std::fs::canonicalize(&effective.path).map_err(|error| error.to_string())?;
        let absolute = std::fs::canonicalize(root.join(&relative)).map_err(|error| {
            tracing::debug!(error = %error, "project file could not be resolved");
            "That file is no longer there.".to_owned()
        })?;
        if !absolute.starts_with(&root) {
            return Err("That file is outside the project.".to_owned());
        }
        let editor = {
            let coach = self.coach.lock().expect("coach mutex is not poisoned");
            mapping::editor_kind(&coach.editor_app).to_owned()
        };
        let url = mapping::editor_open_url(&editor, &absolute.to_string_lossy(), line);
        open::that(&url).map_err(|error| {
            tracing::warn!(error = %error, editor, "could not open the project file");
            "Could not open the editor.".to_owned()
        })
    }

    /// The text of a shared project file for the Code tab's preview (C15 §3).
    ///
    /// The text comes from the scanner's in-memory copy of the last
    /// `workspace.sync` scan: the disk is never read again, so a secret file,
    /// an ignored file or a file over the size limit stays unreadable however
    /// the path is spelled. The text is capped so one big file cannot stall the
    /// overlay.
    pub fn workspace_file_text(&self, path: &str) -> Result<ProjectFileText, String> {
        let relative = project_relative_path(path)?;
        let Some(effective) = self.effective_workspace() else {
            return Err("Connect a project first.".to_owned());
        };
        let wanted = std::path::Path::new(&effective.path);
        let wanted = std::fs::canonicalize(wanted).unwrap_or_else(|_| wanted.to_path_buf());
        let text = {
            let state = self
                .workspace
                .lock()
                .expect("workspace mutex is not poisoned");
            state
                .scanner
                .as_ref()
                // After a folder switch the old scanner may linger until the
                // next scan: never show the previous project's files.
                .filter(|scanner| {
                    let root = scanner.root();
                    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()) == wanted
                })
                .and_then(|scanner| scanner.file_text(&relative))
                .map(str::to_owned)
        };
        let Some(text) = text else {
            return Err("That file is not shared.".to_owned());
        };
        let (text, truncated) = preview_text(&text);
        Ok(ProjectFileText {
            path: relative.clone(),
            text,
            truncated,
            language: language_for_path(&relative).to_owned(),
        })
    }

    /// The active meeting's Series (folder id), when it is a named folder.
    fn active_series(&self) -> Option<String> {
        let state = self
            .meetings
            .lock()
            .expect("meetings mutex is not poisoned");
        let meeting = state.active.as_ref()?;
        let folder = state.store.folder(&meeting.folder).ok().flatten()?;
        (!folder.auto).then_some(folder.id)
    }

    /// Share `path` for the current call.
    ///
    /// A folder chosen in a Series is remembered for that Series, so the next
    /// call there shares it automatically. The manual config is never written
    /// here (see [`Self::set_manual_workspace`]).
    pub fn share_folder(
        &self,
        path: &str,
        source: WorkspaceSource,
        series: Option<String>,
        confirmed: bool,
        connect_source: ConnectSource,
    ) {
        let path = path.trim().to_owned();
        if path.is_empty() || !Path::new(&path).is_dir() {
            tracing::warn!(
                path,
                "ignoring a share request for a folder that is not a directory"
            );
            return;
        }
        let name = folder_name(&path);
        if source != WorkspaceSource::Manual
            && let Some(series_id) = series.as_deref()
            && let Err(error) = self
                .project
                .set(series_id, &path, crate::meetings::now_millis())
        {
            tracing::warn!(error = %error, "could not remember the Series project folder");
        }
        *self.share.lock().expect("share mutex is not poisoned") = Some(ActiveShare {
            path,
            name: name.clone(),
            source,
            series,
        });
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.overlay.set_share_prompt(None);
        self.overlay.set_project_prompt(None);
        self.overlay.set_detected_project(None);
        {
            let mut coach = self.coach.lock().expect("coach mutex is not poisoned");
            coach.prompt = None;
            coach.detected = None;
            coach.active_file = None;
        }
        self.request_workspace_full();
        self.overlay.set_shared(Some(SharedFolder {
            name,
            files: 0,
            source,
        }));
        self.publish_state();
        // C14 §1: record how the folder got connected (never its path).
        crate::telemetry::track(
            "project_connected",
            &[("source", serde_json::json!(connect_source.as_str()))],
        );
        // Report the share once the scan knows the file count (C11
        // `project_shared`); `confirmed` is whether the user picked it.
        *self
            .pending_project_share
            .lock()
            .expect("share mutex is not poisoned") = Some(confirmed);
        tracing::info!(
            source = source.as_str(),
            "sharing a project folder for this call"
        );
    }

    /// Set the manual project folder in `config.toml` and share it.
    pub fn set_manual_workspace(&self, path: &str) -> Result<(), String> {
        let path = path.trim();
        if path.is_empty() || !Path::new(path).is_dir() {
            return Err("Choose an existing folder.".to_owned());
        }
        {
            let mut config = self.config.lock().expect("config mutex is not poisoned");
            config.project.workspace_dir = path.to_owned();
        }
        let mut file = ConfigFile::load(&self.config_path).map_err(|error| error.to_string())?;
        file.set_string("project.workspace_dir", path)
            .map_err(|error| error.to_string())?;
        file.save().map_err(|error| error.to_string())?;

        *self.share.lock().expect("share mutex is not poisoned") = None;
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.overlay.set_share_prompt(None);
        self.overlay.set_share_notice(None);
        self.overlay.set_project_prompt(None);
        self.overlay.set_detected_project(None);
        self.request_workspace_full();
        self.overlay.set_shared(Some(SharedFolder {
            name: folder_name(path),
            files: 0,
            source: WorkspaceSource::Manual,
        }));
        self.publish_state();
        crate::telemetry::track(
            "project_connected",
            &[("source", serde_json::json!(ConnectSource::Manual.as_str()))],
        );
        Ok(())
    }

    /// Stop sharing: clear the call's folder, the manual override and the
    /// Series memory for the folder that was shared.
    pub fn stop_sharing(&self) {
        let share = self
            .share
            .lock()
            .expect("share mutex is not poisoned")
            .take();
        if let Some(series_id) = share.as_ref().and_then(|share| share.series.as_deref())
            && let Err(error) = self.project.clear(series_id)
        {
            tracing::warn!(error = %error, "could not clear the Series project folder");
        }
        self.clear_manual_workspace();
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.overlay.set_shared(None);
        self.overlay.set_share_prompt(None);
        self.overlay.set_share_notice(None);
        self.overlay.set_project_prompt(None);
        self.overlay.set_detected_project(None);
        self.request_workspace_full();
        self.publish_state();
        // Send `workspace.clear` now rather than waiting for the next tick.
        self.scan_workspace();
    }

    /// Clear the manual `project.workspace_dir` override, if any.
    fn clear_manual_workspace(&self) {
        if self.config().project.workspace_dir.trim().is_empty() {
            return;
        }
        {
            let mut config = self.config.lock().expect("config mutex is not poisoned");
            config.project.workspace_dir.clear();
        }
        if let Ok(mut file) = ConfigFile::load(&self.config_path) {
            let _ = file.set_string("project.workspace_dir", "");
            let _ = file.save();
        }
    }

    /// Offer to share a project folder when a call starts.
    ///
    /// A Series with a remembered folder that still exists is shared at once
    /// (with a non-blocking notice); otherwise detection runs once, on a
    /// background thread, and offers the best candidate.
    pub fn maybe_offer_share(self: &Arc<Self>) {
        if self.workspace_shared() {
            return;
        }
        let series = self.active_series();
        if let Some(series_id) = series.as_deref()
            && let Some(path) = self.project.get(series_id)
            && Path::new(&path).is_dir()
        {
            let name = folder_name(&path);
            self.share_folder(
                &path,
                WorkspaceSource::Series,
                Some(series_id.to_owned()),
                false,
                ConnectSource::Series,
            );
            self.share_asked.store(true, Ordering::Release);
            self.overlay.set_share_notice(Some(ShareNotice {
                name,
                source: WorkspaceSource::Series,
            }));
            self.publish_state();
            return;
        }
        if self.share_asked.swap(true, Ordering::AcqRel) {
            return;
        }
        self.spawn_detection(series);
    }

    /// Run project detection off the audio path, then offer the top candidate.
    fn spawn_detection(self: &Arc<Self>, series: Option<String>) {
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            let mut recent = session.project.recent_dirs(8);
            let manual = session.config().project.workspace_dir.trim().to_owned();
            if !manual.is_empty() {
                let manual = std::path::PathBuf::from(manual);
                if !recent.contains(&manual) {
                    recent.push(manual);
                }
            }
            let candidate = project_detect::detect(&recent).into_iter().next();
            if let Some(candidate) = candidate {
                session.offer_candidate(candidate, series);
            }
        });
    }

    /// Show the "share this folder" prompt for `candidate`.
    fn offer_candidate(&self, candidate: ProjectCandidate, series: Option<String>) {
        if !self.has_active_meeting() || self.workspace_shared() {
            return;
        }
        let path = candidate.path.to_string_lossy().into_owned();
        let name = folder_name(&path);
        *self
            .pending_share
            .lock()
            .expect("pending share mutex is not poisoned") = Some(PendingShare {
            path: candidate.path,
            series,
        });
        self.overlay.set_share_prompt(Some(SharePrompt {
            name,
            path: shorten_home(&path),
            source: candidate_source_str(candidate.source).to_owned(),
            app_name: candidate.app_name,
        }));
        self.publish_state();
    }

    /// Accept the offered folder (the Share button).
    pub fn accept_share(&self) {
        let Some(pending) = self
            .pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take()
        else {
            return;
        };
        let path = pending.path.to_string_lossy().into_owned();
        self.share_folder(
            &path,
            WorkspaceSource::Detected,
            pending.series,
            true,
            ConnectSource::Editor,
        );
    }

    /// Dismiss the offered folder for this call (the Not now button).
    pub fn dismiss_share(&self) {
        self.pending_share
            .lock()
            .expect("pending share mutex is not poisoned")
            .take();
        self.overlay.set_share_prompt(None);
        self.publish_state();
    }

    /// Share a folder the user picked from the native picker.
    pub fn share_picked(&self, path: &str) {
        let series = self.active_series();
        self.share_folder(
            path,
            WorkspaceSource::Detected,
            series,
            true,
            ConnectSource::Manual,
        );
    }

    /// Offer project sharing when the meeting turns to code or design.
    pub fn note_topic(self: &Arc<Self>, title: &str) {
        if is_coding_topic(title) {
            self.maybe_offer_share();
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

    /// Start listening. Listening only happens inside a meeting, so this opens
    /// a new meeting first when there is none (`fclues listen`, the shortcut,
    /// the tray and the microphone button all come through here).
    ///
    /// With no active meeting and `meeting.ask_on_listen` on, it first asks
    /// "series or a quick meeting"; a second press while that chooser is up
    /// takes the quick path. See [`listen_action`] for the decision.
    pub fn start_voice(self: &Arc<Self>) {
        let action = listen_action(
            self.has_active_meeting(),
            self.manual_prompt_showing(),
            self.ask_on_listen(),
        );
        match action {
            ListenAction::Listen => self.start_voice_inner(),
            ListenAction::QuickMeeting => self.begin_quick_meeting(),
            ListenAction::Prompt => self.show_listen_prompt(),
        }
    }

    /// Whether `meeting.ask_on_listen` is on.
    fn ask_on_listen(&self) -> bool {
        self.config().meeting.ask_on_listen
    }

    /// True while the manual "Start listening" chooser is up (not a detected
    /// call prompt).
    fn manual_prompt_showing(&self) -> bool {
        self.overlay
            .snapshot()
            .call
            .is_some_and(|call| call.source == CallPromptSource::Manual)
    }

    /// Start a quick meeting in its own hidden auto folder; it starts listening
    /// as it opens (the old immediate behaviour).
    fn begin_quick_meeting(self: &Arc<Self>) {
        if let Err(error) = self.start_meeting(None, None, None) {
            tracing::warn!(error = %error, "could not start a meeting for listening");
        }
    }

    /// Offer the series-or-quick chooser before listening with no active
    /// meeting. Nothing starts until the user picks (the page's Continue / New
    /// meeting / Pick series / Dismiss, wired to the call-prompt commands).
    fn show_listen_prompt(&self) {
        let prompt = CallPrompt::manual(self.recent_named_folder());
        self.present_call_prompt(prompt);
    }

    /// The most recently created meeting's named folder, for the manual
    /// chooser's "Continue" option. Quick meetings (auto folders) are skipped.
    /// `None` when `ui.suggest_folders` is off or there is no named folder yet.
    fn recent_named_folder(&self) -> Option<SuggestedFolder> {
        if !self.suggest_folders_enabled() {
            return None;
        }
        let store = self.store().ok()?;
        let view = store.list().ok()?;
        let folder_id = view
            .meetings
            .iter()
            .find(|meeting| !meeting.folder_auto)
            .map(|meeting| meeting.folder_id.clone())?;
        let folder = store.folder(&folder_id).ok().flatten()?;
        if folder.auto {
            return None;
        }
        Some(SuggestedFolder {
            id: folder.id,
            name: folder.name,
        })
    }

    /// Start listening: `voice.start` plus system audio (and mic if configured).
    fn start_voice_inner(self: &Arc<Self>) {
        if self.voice_listening.swap(true, Ordering::AcqRel) {
            return;
        }
        // Start listening counts as speech activity: the silence clock begins
        // now rather than when the previous tick ran.
        self.note_speech(crate::meetings::now_millis());
        let config = self.config();
        self.send_json(mapping::voice_start_frame(&config.voice.spoken_language));
        let options = AudioOptions {
            capture_mic: config.voice.capture_mic,
            helper_path: self.helper_path(),
        };
        // Shortcuts, buttons and the tray call this on the main thread, which has
        // no Tokio runtime; spawning the audio helper there panics and aborts.
        let runtime = tauri::async_runtime::handle();
        let _runtime = runtime.inner().enter();
        match AudioCapture::start(options) {
            Ok(capture) => {
                self.forward_audio(&capture);
                *self.capture.lock().expect("capture mutex is not poisoned") = Some(capture);
                // A card from an earlier failure is stale now.
                self.overlay.set_listening(true);
                self.publish_state();
            }
            Err(error) => {
                tracing::warn!(error = %error, "could not start system audio capture");
                self.voice_listening.store(false, Ordering::Release);
                self.send_json(mapping::voice_stop_frame());
                self.report_capture_card(overlay::capture_card(&error));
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
        self.overlay.set_listening(false);
        self.publish_state();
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
        // Shortcuts, buttons and the tray call this on the main thread, which has
        // no Tokio runtime; spawning the audio helper there panics and aborts.
        let runtime = tauri::async_runtime::handle();
        let _runtime = runtime.inner().enter();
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
                self.report_capture_card(overlay::capture_card(&error));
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

    /// Open the permission checklist (the Permissions section in Settings).
    pub fn show_permissions(&self) {
        windows::show_settings_section(&self.app, "permissions");
    }

    /// Once per run, open the checklist if something needed is not allowed yet.
    fn check_permissions_once(self: &Arc<Self>) {
        static CHECKED: std::sync::Once = std::sync::Once::new();
        CHECKED.call_once(|| {
            let session = Arc::clone(self);
            std::thread::spawn(move || {
                let mic_missing = session.config().voice.capture_mic
                    && permissions::microphone_status(&session.helper_path())
                        != Permission::Granted;
                let screen = permissions::screen_status();
                // Seen granted here for the first time? That is an onboarding
                // step (C11 §9.2).
                crate::telemetry::note_screen_permission(screen);
                if mic_missing || screen != Permission::Granted {
                    session.show_permission_card();
                }
            });
        });
    }

    /// Show the permission checklist as an overlay card (the automatic
    /// first-run prompt and capture failures).
    pub fn show_permission_card(&self) {
        self.overlay.set_permissions(true);
        windows::show_overlay(&self.app);
        self.publish_state();
    }

    /// The resolved `finalclues-audio-tap` helper path.
    pub(crate) fn helper_path(&self) -> PathBuf {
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

    /// `board.select`: the user picked a board tab (C13).
    pub fn board_select(&self, board: &str) {
        let id = self.next_request_id("board-select");
        self.send_json(mapping::board_select_frame(&id, board));
    }

    /// `board.focus`: the user clicked a block (C13; empty clears it).
    pub fn board_focus(&self, block: &str) {
        let id = self.next_request_id("board-focus");
        self.send_json(mapping::board_focus_frame(&id, block));
    }

    /// `panel.restore`: make an archived panel item current again (C15 §1).
    pub fn restore_panel(&self, id: &str, _item: Value) {
        let id = id.trim();
        if id.is_empty() {
            return;
        }
        self.send_json(mapping::panel_restore_frame(id));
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

    /// Send a typed question through the same answer path as a spoken turn.
    ///
    /// In Notes mode nothing is sent; the caller shows the "Switch to Assist to
    /// ask" toast instead of an error.
    pub fn ask_question(&self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Type a question first.".to_owned());
        }
        if self.is_notes_mode() {
            self.notify_notes_mode();
            return Err("mode_notes".to_owned());
        }
        if !self.is_connected() {
            return Err("Ask again once the connection is back.".to_owned());
        }
        let id = self.next_request_id("ask");
        self.send_json(mapping::chat_ask_frame(&id, text));
        Ok(())
    }

    /// Take a screenshot and send it as a new or continued thread.
    pub fn screenshot(self: &Arc<Self>, continue_thread: bool) {
        if self.is_notes_mode() {
            self.notify_notes_mode();
            return;
        }
        let mode = if continue_thread { "continue" } else { "new" };
        self.spawn_capture(mode, None, None);
    }

    /// The camera button in the live meeting header (C15 §2).
    ///
    /// It takes the same capture as the `screenshot` shortcut: a new candidate
    /// turn answered from the screen. The page shows a spinner from
    /// `camera-state` and a short error when Screen Recording is denied.
    pub fn camera_capture(self: &Arc<Self>) {
        if self.is_notes_mode() {
            self.notify_notes_mode();
            self.emit_camera_state("failed", "Switch to Assist to capture the screen.");
            return;
        }
        if self.capture_gate.in_flight() {
            self.emit_camera_state("failed", "A screenshot is already being taken.");
            return;
        }
        self.spawn_capture_with("new", None, None, true);
    }

    /// Tell the page about a camera capture (`started`, `done`, `failed`).
    fn emit_camera_state(&self, state: &str, message: &str) {
        self.emitter.emit(
            WindowTarget::Overlay,
            "camera-state",
            serde_json::json!({ "state": state, "message": message }),
        );
    }

    /// Capture an error screenshot and send `error.capture`.
    pub fn capture_error(self: &Arc<Self>) {
        if self.is_notes_mode() {
            self.notify_notes_mode();
            return;
        }
        if !self.capture_gate.try_begin() {
            tracing::info!("error capture ignored: a capture is already in flight");
            return;
        }
        let session = Arc::clone(self);
        std::thread::spawn(move || {
            match capture_screenshot(foxai_capture::ScreenshotOptions::default()) {
                Ok(shot) => {
                    session.send_json(mapping::error_capture_frame(&shot.png));
                    session.emitter.emit(
                        WindowTarget::Overlay,
                        "toast",
                        serde_json::json!({ "message": "Screenshot taken to check the error" }),
                    );
                }
                Err(error) => session.report_capture_card(overlay::capture_error_card(&error)),
            }
            session.capture_gate.finish();
        });
    }

    /// Handle a server `screen.capture` request (automatic screenshot).
    pub fn handle_screen_capture(self: &Arc<Self>, frame: &ScreenCapture) {
        // A Notes-mode session never gets this frame from a conforming server,
        // but an older server may still ask: do not capture or spend credits.
        if self.is_notes_mode() {
            tracing::info!("automatic screenshot ignored: Notes mode");
            return;
        }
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
        self.spawn_capture_with(mode, prompt, turn_id, false);
    }

    /// Capture and send one screenshot; `camera` adds the page's spinner events.
    fn spawn_capture_with(
        self: &Arc<Self>,
        mode: &'static str,
        prompt: Option<String>,
        turn_id: Option<String>,
        camera: bool,
    ) {
        if !self.capture_gate.try_begin() {
            tracing::info!("screenshot ignored: a capture is already in flight");
            if camera {
                self.emit_camera_state("failed", "A screenshot is already being taken.");
            }
            return;
        }
        if self.current_backend().is_none() {
            self.capture_gate.finish();
            tracing::info!("screenshot ignored: not connected");
            if camera {
                self.emit_camera_state("failed", "Screenshot again once the connection is back.");
            }
            return;
        }
        if camera {
            crate::telemetry::track(
                "manual_capture",
                &[("source", serde_json::json!("camera_button"))],
            );
            self.emit_camera_state("started", "");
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
                    session.screenshots.fetch_add(1, Ordering::Relaxed);
                    session.emitter.emit(
                        WindowTarget::Overlay,
                        "toast",
                        serde_json::json!({ "message": "Screenshot taken" }),
                    );
                    if camera {
                        session.emit_camera_state("done", "");
                    }
                }
                Err(error) => {
                    let message = camera_capture_error(&error);
                    session.report_capture_card(overlay::capture_error_card(&error));
                    if camera {
                        session.emit_camera_state("failed", message);
                    }
                }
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
        self.overlay.set_connection(if connected {
            Connection::Connected
        } else {
            Connection::Reconnecting
        });
        self.publish_state();
    }

    /// Open one realtime connection and pump its events until it ends.
    async fn connect_and_run(self: &Arc<Self>) -> Outcome {
        // The attempt's sign-in generation: an auth failure whose attempt began
        // before the latest sign-in is stale and must not sign the user out.
        let attempt_generation = self.overlay.sign_in_generation();
        let config = self.config();
        let mut realtime_config = RealtimeConfig::new(config.account.realtime_url.clone());
        // Tell fox-realtime whether it may send PostHog events for this session
        // (C3/C11): `false` when local analytics is off.
        realtime_config.analytics = crate::telemetry::analytics_enabled();
        let handle = RealtimeClient::connect(realtime_config, Arc::clone(&self.auth));
        let backend: Arc<dyn Backend> = Arc::new(handle.clone());
        *self.backend.lock().expect("backend mutex is not poisoned") = Some(Arc::clone(&backend));
        *self
            .realtime
            .lock()
            .expect("realtime mutex is not poisoned") = Some(handle.clone());

        let sink = AppSink::new(Arc::clone(&self.emitter), Some(Arc::clone(&self.overlay)));
        let mut events = handle.events();
        // A connection attempt that never completes a handshake could not
        // reach the server (offline), which is a different card from a
        // connection that dropped (reconnecting).
        let mut handshake_completed = false;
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
                    handshake_completed = true;
                    self.set_connected(true);
                    self.check_permissions_once();
                    let config = self.config();
                    let voice_start = self.voice_listening.load(Ordering::Acquire);
                    let (active, folder) = {
                        let state = self
                            .meetings
                            .lock()
                            .expect("meetings mutex is not poisoned");
                        let folder = state
                            .active
                            .as_ref()
                            .and_then(|meeting| state.store.folder(&meeting.folder).ok().flatten());
                        (state.active.clone(), folder)
                    };
                    let plan = plan_meeting_start(
                        folder.as_ref(),
                        self.memory_acknowledged(),
                        ModeDefaults::from_config(&config),
                    );
                    let meeting = active.as_ref().map(|meeting| MeetingStart {
                        meeting_id: meeting.cloud_id.as_deref(),
                        folder_id: plan.folder_cloud.as_deref(),
                        title: &meeting.title,
                        source_app: "",
                        // The document's server-confirmed mode survives a
                        // reconnect; the configured defaults only start a new
                        // meeting.
                        mode: meeting.mode.as_str(),
                        memory: plan.memory,
                    });
                    let backend = self.current_backend();
                    // A fresh server session has no state and gets the sticky
                    // setup re-sent (including the meeting identity, before
                    // `voice.start`); a resumed one keeps it. Either way, the
                    // clears dropped during the gap are replayed (C3 "Resume
                    // after a dropped connection").
                    if self.outbound.on_connected(
                        backend.as_deref(),
                        resumed,
                        &config,
                        voice_start,
                        meeting.as_ref(),
                    ) {
                        self.request_workspace_full();
                    }
                }
                RealtimeEvent::Frame(value) => {
                    let frame = ServerFrame::from_value(value.clone());
                    if let ServerFrame::ScreenCapture(frame) = &frame {
                        self.handle_screen_capture(frame);
                    }
                    if let ServerFrame::Topic(topic) = &frame {
                        self.note_topic(&topic.title);
                    }
                    if let ServerFrame::ProjectHint(hint) = &frame {
                        self.handle_project_hint(hint);
                    }
                    self.observe_meeting_frame(&frame);
                    sink.send(value);
                }
                RealtimeEvent::Disconnected { .. } => self.set_connected(false),
                RealtimeEvent::Fatal(reason) => break self.on_fatal(reason, attempt_generation),
            }
        };

        self.set_connected(false);
        if !handshake_completed {
            self.overlay.set_connection(Connection::Offline);
            self.publish_state();
        }
        self.stop_voice();
        self.stop_dictation();
        *self.backend.lock().expect("backend mutex is not poisoned") = None;
        *self
            .realtime
            .lock()
            .expect("realtime mutex is not poisoned") = None;
        outcome
    }

    fn on_fatal(&self, reason: foxai_realtime::FatalReason, attempt_generation: u64) -> Outcome {
        match overlay::fatal_outcome(&reason) {
            FatalOutcome::Notice { message } => {
                // C5: the notice is read and accepted on the website. The card
                // opens it in the browser; the cached token is dropped so the
                // next reconnect fetches a fresh one, which carries the new
                // version as soon as the user accepts, and the card clears.
                self.auth.forget_access_token();
                self.overlay.set_notice_pending(true);
                windows::show_overlay(&self.app);
                self.publish_state();
                self.emitter.emit(
                    WindowTarget::Settings,
                    "fatal",
                    serde_json::json!({
                        "kind": "notice", "section": "notice", "message": message,
                    }),
                );
                Outcome::Reconnect
            }
            FatalOutcome::SignedOut => {
                // A failure from an attempt that began before the latest
                // sign-in is stale: the account is fine, so keep it and retry
                // instead of wiping the fresh credentials.
                if self.overlay.auth_failure_is_stale(attempt_generation) {
                    tracing::info!("ignoring an auth failure from before the latest sign-in");
                    return Outcome::Reconnect;
                }
                // C8 §4/§6: the device was revoked elsewhere (the server's
                // `4401`): there is nothing to refresh, so clear it locally and
                // stay signed out. A `session expired` refresh, however, is
                // only a sign-out when the token store is genuinely empty or
                // readable-and-empty; a read error is not a sign-out.
                let needs_login = matches!(reason, foxai_realtime::FatalReason::NeedsLogin);
                if needs_login && !matches!(self.auth.login_state(), LoginState::SignedOut) {
                    tracing::info!("auth failed but a token is still stored; reconnecting");
                    return Outcome::Reconnect;
                }
                self.on_signed_out();
                Outcome::Reconnect
            }
            FatalOutcome::Card { card, stop } => {
                if card.kind == CardKind::OutOfCredits {
                    self.overlay.set_balance_warning(true, "");
                }
                self.overlay.set_fatal_card(card);
                windows::show_overlay(&self.app);
                self.publish_state();
                if stop {
                    Outcome::Stop
                } else {
                    Outcome::Reconnect
                }
            }
        }
    }
}

/// How long after a code view was shown the screen detector still treats the
/// meeting as a coding session (C14 §6 "the code tab is active").
const CODE_ACTIVITY_MS: u64 = 5 * 60 * 1_000;

/// The short toast text for a failed camera capture (C15 §2).
fn camera_capture_error(error: &foxai_capture::CaptureError) -> &'static str {
    match error {
        foxai_capture::CaptureError::PermissionDenied { .. } => {
            "Screen Recording is off — allow it in System Settings, then retry."
        }
        _ => "The screenshot could not be taken.",
    }
}

/// The title a meeting started from a detected call gets: "Zoom call".
fn call_title(app: &str) -> String {
    let app = app.trim();
    if app.is_empty() {
        "Call".to_owned()
    } else {
        format!("{app} call")
    }
}

/// The last path component of `path`, or the path itself when it has none.
fn folder_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

/// True when `excluded` names the frontmost `app` (case-insensitive substring).
fn app_matches(excluded: &str, app: &str) -> bool {
    let excluded = excluded.trim().to_ascii_lowercase();
    if excluded.is_empty() {
        return false;
    }
    app.trim().to_ascii_lowercase().contains(&excluded)
}

/// The active file as a path relative to the connected folder when possible.
///
/// An absolute file inside the folder loses its prefix; anything else falls
/// back to the file's base name, so a local path outside the project is never
/// sent.
fn relative_to_folder(folder: &str, file: &str) -> String {
    let file = file.trim().replace('\\', "/");
    let folder = folder.trim().trim_end_matches('/');
    if file.is_empty() {
        return String::new();
    }
    if !folder.is_empty()
        && let Some(rest) = file.strip_prefix(folder)
        // Only at a path boundary: `/code/api2/x` is not inside `/code/api`.
        && rest.starts_with('/')
    {
        let rest = rest.trim_start_matches('/');
        if !rest.is_empty() {
            return rest.to_owned();
        }
    }
    if looks_absolute(&file) {
        return file.rsplit('/').next().unwrap_or(file.as_str()).to_owned();
    }
    file
}

/// Whether a `/`-separated path is absolute on any OS (`/x`, `C:/x`, `//host/x`),
/// so a file outside the project never leaks its directory on either platform.
fn looks_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/')
}

/// Replace the user's home prefix with `~` for display.
pub(crate) fn shorten_home(path: &str) -> String {
    if let Some(home) = dirs::home_dir() {
        let home = home.to_string_lossy();
        if let Some(rest) = path.strip_prefix(home.as_ref()) {
            return format!("~{rest}");
        }
    }
    path.to_owned()
}

/// The wire value for a detection source.
fn candidate_source_str(source: foxai_capture::CandidateSource) -> &'static str {
    match source {
        foxai_capture::CandidateSource::Editor => "editor",
        foxai_capture::CandidateSource::Terminal => "terminal",
        foxai_capture::CandidateSource::RecentRepo => "recent_repo",
    }
}

/// True when a topic title suggests code or design work.
fn is_coding_topic(title: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "code",
        "coding",
        "function",
        "class",
        "api",
        "bug",
        "debug",
        "refactor",
        "database",
        "schema",
        "algorithm",
        "architecture",
        "design",
        "diagram",
        "system",
        "implementation",
        "test",
        "deploy",
        "infrastructure",
        "repository",
    ];
    let title = title.to_ascii_lowercase();
    title
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| KEYWORDS.contains(&word))
}

/// Whole minutes as milliseconds (negative values clamp to zero).
fn minutes_to_ms(minutes: i64) -> u64 {
    minutes.max(0) as u64 * 60_000
}

/// The header the page shows for a meeting.
fn meeting_header(store: &MeetingStore, meeting: &Meeting, read_only: bool) -> MeetingHeader {
    let folder = store.folder(&meeting.folder).ok().flatten();
    MeetingHeader {
        id: meeting.id.clone(),
        title: meeting.title.clone(),
        folder_id: meeting.folder.clone(),
        folder_name: folder
            .as_ref()
            .map(|folder| folder.name.clone())
            .unwrap_or_default(),
        folder_auto: folder.as_ref().is_some_and(|folder| folder.auto),
        read_only,
        mode: meeting.mode,
    }
}

/// True when a server frame shows speech activity that resets the silence clock.
///
/// `transcript.partial`/`transcript.segment` are the live and final interviewer
/// text; `transcript.turn_end` closes a turn (an ignored turn does not count);
/// `voice.status` `starting`/`listening` and a dictation turn are the user's own
/// voice activity. Everything else leaves the clock alone.
fn is_speech_frame(frame: &ServerFrame) -> bool {
    match frame {
        ServerFrame::TranscriptPartial(_) | ServerFrame::TranscriptSegment(_) => true,
        ServerFrame::TranscriptTurnEnd(turn) => !turn.ignored,
        ServerFrame::VoiceStatus(voice) => voice.state == "starting" || voice.state == "listening",
        ServerFrame::DictationStatus(dictation) => {
            dictation.state == "recording"
                || (dictation.state == "done" && !dictation.text.is_empty())
        }
        _ => false,
    }
}

/// Fold one frame into the active meeting. Returns true when it changed.
fn apply_meeting_frame(
    meeting: &mut Meeting,
    memory_sources: &mut BTreeMap<String, Vec<AnswerSource>>,
    frame: &ServerFrame,
    now: u64,
) -> bool {
    match frame {
        ServerFrame::TranscriptSegment(segment) => {
            upsert_turn(meeting, &segment.turn_id, &segment.text, now)
        }
        ServerFrame::MemoryUsed(used) => record_memory_used(meeting, memory_sources, used),
        ServerFrame::ChatAnswerDone(answer) => push_answer(
            meeting,
            memory_sources,
            &answer.turn_id,
            &answer.text,
            answer.confidence.as_deref(),
            "say",
            now,
        ),
        ServerFrame::WindowStart(start) => {
            if start.turn_id.is_empty() || start.view.is_empty() {
                return false;
            }
            let changed = meeting.views.get(&start.turn_id) != Some(&start.view);
            meeting
                .views
                .insert(start.turn_id.clone(), start.view.clone());
            changed
        }
        ServerFrame::WindowDone(done) if done.window == "primary" => {
            let view = meeting
                .views
                .get(&done.turn_id)
                .cloned()
                .unwrap_or_else(|| "notes".to_owned());
            push_answer(
                meeting,
                memory_sources,
                &done.turn_id,
                &done.markdown,
                done.confidence.as_deref(),
                &view,
                now,
            )
        }
        ServerFrame::Topic(topic) => {
            let title = topic.title.trim();
            if title.is_empty() || meeting.topics.last().map(String::as_str) == Some(title) {
                return false;
            }
            meeting.topics.push(title.to_owned());
            true
        }
        ServerFrame::MeetingMode(echo) => meeting.record_mode(MeetingMode::parse(&echo.mode), now),
        _ => false,
    }
}

/// Attach the earlier meetings a turn drew on to that turn's answers.
///
/// The `memory.used` frame can arrive before its answer, so the sources are
/// also remembered by turn id and copied onto the answer when it is written.
fn record_memory_used(
    meeting: &mut Meeting,
    memory_sources: &mut BTreeMap<String, Vec<AnswerSource>>,
    frame: &crate::frames::MemoryUsed,
) -> bool {
    let turn_id = frame.turn_id.trim();
    if turn_id.is_empty() {
        return false;
    }
    let sources: Vec<AnswerSource> = frame
        .titles
        .iter()
        .enumerate()
        .map(|(index, title)| AnswerSource {
            title: title.clone(),
            date: frame.dates.get(index).cloned().unwrap_or_default(),
        })
        .collect();
    let mut changed = false;
    for answer in meeting
        .answers
        .iter_mut()
        .filter(|answer| answer.turn_id == turn_id)
    {
        if answer.sources != sources {
            answer.sources = sources.clone();
            changed = true;
        }
    }
    memory_sources.insert(turn_id.to_owned(), sources);
    changed
}

/// Add or update a transcript turn (partials and the final segment share an id).
fn upsert_turn(meeting: &mut Meeting, turn_id: &str, text: &str, now: u64) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    if !turn_id.is_empty()
        && let Some(existing) = meeting
            .transcript
            .iter_mut()
            .find(|turn| turn.turn_id == turn_id)
    {
        if existing.text == text {
            return false;
        }
        existing.text = text.to_owned();
        existing.at = now;
        return true;
    }
    meeting.transcript.push(crate::meetings::TranscriptTurn {
        turn_id: turn_id.to_owned(),
        text: text.to_owned(),
        at: now,
    });
    true
}

/// Add or replace the answer for one turn/view.
///
/// `confidence` is the C3 marker (`"low"` when the model is unsure); `None`
/// means confident and is stored as no field.
fn push_answer(
    meeting: &mut Meeting,
    memory_sources: &mut BTreeMap<String, Vec<AnswerSource>>,
    turn_id: &str,
    text: &str,
    confidence: Option<&str>,
    view: &str,
    now: u64,
) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let confidence = confidence.map(str::to_owned);
    if let Some(existing) = meeting
        .answers
        .iter_mut()
        .find(|answer| answer.turn_id == turn_id && answer.view == view)
    {
        if existing.text == text && existing.confidence == confidence {
            return false;
        }
        existing.text = text.to_owned();
        existing.at = now;
        existing.confidence = confidence;
        return true;
    }
    let sources = memory_sources.get(turn_id).cloned().unwrap_or_default();
    meeting.answers.push(crate::meetings::Answer {
        turn_id: turn_id.to_owned(),
        text: text.to_owned(),
        view: view.to_owned(),
        at: now,
        sources,
        confidence,
    });
    true
}

/// Whether the supervisor must raise the signed-out card on this pass.
///
/// `signed_in` is the freshly-read account state and `already_shown` records
/// whether the card was raised for the current signed-out spell. It is shown
/// once per spell (the first pass, and again after a sign-out or revocation,
/// when the caller clears the flag on a signed-in pass); later passes only
/// refresh its state, so hiding the overlay sticks.
pub(crate) fn signed_out_prompt_needed(signed_in: bool, already_shown: bool) -> bool {
    !signed_in && !already_shown
}

/// What the supervisor does for a freshly-read login state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountAction {
    /// Connect: a token is stored.
    Connect,
    /// Show (or refresh) the signed-out card.
    SignedOut,
    /// The token store could not be read: keep the previous state and retry on
    /// the next pass instead of flashing the sign-in screen.
    KeepState,
}

/// The supervisor's action for a freshly-read [`LoginState`].
pub(crate) fn account_action(state: LoginState) -> AccountAction {
    match state {
        LoginState::SignedIn => AccountAction::Connect,
        LoginState::SignedOut => AccountAction::SignedOut,
        LoginState::Unknown => AccountAction::KeepState,
    }
}

/// Login supervision: connect when logged in, show the signed-out card
/// otherwise, retrying every 10 seconds until the app exits. The account is
/// re-read on every pass, so a login done with `fclues login` in a terminal is
/// picked up automatically; a permanent stop (`4409`, `4426`, protocol errors)
/// ends the loop.
pub async fn supervise(session: Arc<Session>) {
    // True once the signed-out card was raised for the current signed-out
    // spell; reset whenever the user is signed in.
    let mut signed_out_shown = false;
    loop {
        // The account may have changed (sign-in in a terminal, `ua` claim,
        // sign-out): keep Sentry/PostHog identity in step.
        session.sync_telemetry_identity();
        match account_action(session.refresh_account()) {
            AccountAction::Connect => {
                signed_out_shown = false;
                if session.connect_and_run().await == Outcome::Stop {
                    tracing::info!("realtime stopped permanently; not reconnecting");
                    break;
                }
                // A revocation (C3 `4401`) during the connection signs the user
                // out and raises the card itself; treat the spell as already
                // shown.
                if !session.auth.is_logged_in() {
                    signed_out_shown = true;
                }
            }
            AccountAction::SignedOut => {
                if signed_out_prompt_needed(false, signed_out_shown) {
                    signed_out_shown = true;
                    session.prompt_signed_out();
                } else {
                    session.refresh_signed_out();
                }
            }
            // The credentials file could not be read; keep the state we show
            // and retry on the next pass.
            AccountAction::KeepState => {}
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            _ = session.retry.notified() => {}
        }
    }
}

/// While the out-of-credits card is up, watch the balance so a top-up clears it
/// without a restart.
pub async fn watch_credits(session: Arc<Session>) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let card = session.overlay.snapshot().card;
        if card.map(|card| card.kind) != Some(CardKind::OutOfCredits) {
            continue;
        }
        match session.auth.me().await {
            // `-1` means unlimited.
            Ok(me) if me.mins_left != 0 => {
                tracing::info!(mins_left = me.mins_left, "credits are back");
                session.invalidate_mode_rates();
                session.overlay.set_balance_warning(false, "");
                session.overlay.clear_fatal_card();
                session.publish_state();
                session.request_reconnect();
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(error = %error, "could not check the balance"),
        }
    }
}

/// Retry queued cloud changes and reconcile with fox-api (C9).
///
/// Every tick flushes the push queue (failures back off on their own; this loop
/// only asks the queue what is due). A pull runs at start-up, every
/// [`PULL_INTERVAL`], and soon after the UI asked for one — but never closer
/// together than [`PULL_MIN_GAP`] — and only while signed in. A failed pull is
/// retried on the next tick; a signed-out start pulls as soon as the user signs
/// in.
pub fn spawn_cloud_loop(session: Arc<Session>) {
    std::thread::spawn(move || {
        let mut last_pull: Option<Instant> = None;
        loop {
            session.cloud.flush(crate::meetings::now_millis());
            let since = last_pull
                .map(|at: Instant| at.elapsed())
                .unwrap_or(PULL_INTERVAL);
            let wanted = session.take_pull_request();
            if since >= PULL_INTERVAL || (wanted && since >= PULL_MIN_GAP) {
                match session.pull_cloud() {
                    PullAttempt::Done => last_pull = Some(Instant::now()),
                    // A failure (or a signed-out start) is retried on the next
                    // tick, so a network blip does not cost two minutes.
                    PullAttempt::Failed | PullAttempt::SignedOut => last_pull = None,
                }
            } else if wanted {
                // Asked too soon after the last pull: keep the request for a
                // later tick instead of pulling now.
                session.request_pull();
            }
            std::thread::sleep(CLOUD_TICK);
        }
    });
}

/// A project command's path as a relative POSIX path.
///
/// Absolute paths and `..` segments are refused: a project command only ever
/// names a file inside the shared folder. The same rule serves `Open` and the
/// read-only preview.
fn project_relative_path(path: &str) -> Result<String, String> {
    let relative = path.trim().replace('\\', "/");
    if relative.is_empty() {
        return Err("Choose a file first.".to_owned());
    }
    if relative.starts_with('/') || relative.split('/').any(|part| part == "..") {
        return Err("That file is outside the project.".to_owned());
    }
    Ok(relative)
}

/// Cap a project file's text at the preview's size and line limits.
///
/// Returns the text to show and whether anything was cut. A single line longer
/// than the byte cap is cut on a character boundary, so the UTF-8 stays valid.
fn preview_text(text: &str) -> (String, bool) {
    let mut out = String::new();
    let mut truncated = false;
    for (lines, line) in text.split_inclusive('\n').enumerate() {
        if lines >= PROJECT_PREVIEW_MAX_LINES || out.len() + line.len() > PROJECT_PREVIEW_MAX_BYTES
        {
            truncated = true;
            break;
        }
        out.push_str(line);
    }
    if truncated && out.is_empty() {
        let mut end = PROJECT_PREVIEW_MAX_BYTES.min(text.len());
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        out.push_str(&text[..end]);
    }
    (out, truncated)
}

/// The highlighter language for a project file's extension.
///
/// The names match the overlay's highlighter (`lib/highlight.ts`), so the
/// preview lights up exactly like a fenced block of the same language.
fn language_for_path(relative: &str) -> &'static str {
    let extension = Path::new(relative)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "py" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "go" => "go",
        "java" => "java",
        "kt" => "kotlin",
        "rs" => "rust",
        "rb" => "ruby",
        "php" => "php",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "swift" => "swift",
        "sql" => "sql",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "md" => "markdown",
        "html" => "html",
        "css" => "css",
        "sh" => "bash",
        _ => "text",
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

/// Start the 1 Hz code-coach thread (C14).
///
/// Every tick scores the screen and polls git; every fourth tick also reads the
/// frontmost editor window for project detection. Nothing runs outside a
/// connected meeting.
pub fn spawn_coach_loop(session: Arc<Session>) {
    std::thread::spawn(move || {
        let mut ticks: u64 = 0;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let detect = ticks.is_multiple_of(crate::coach::PROJECT_POLL_SECS);
            ticks = ticks.wrapping_add(1);
            session.coach_tick(detect);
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
    meeting: Option<&MeetingStart<'_>>,
) -> Option<ResendSetup> {
    if resumed {
        return None;
    }
    let mut frames = vec![mapping::config_update_frame(config)];
    // A fresh server session lost the meeting identity too; re-identify it
    // before `voice.start` so the reconnect keeps the same cloud meeting.
    if let Some(meeting) = meeting {
        frames.push(mapping::meeting_start_frame(meeting));
    }
    if voice_start {
        frames.push(mapping::voice_start_frame(&config.voice.spoken_language));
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
    fn a_detected_call_names_the_meeting_after_the_app() {
        assert_eq!(call_title("Zoom"), "Zoom call");
        assert_eq!(call_title("  Microsoft Teams "), "Microsoft Teams call");
        assert_eq!(call_title(""), "Call");
    }

    #[test]
    fn non_resumed_session_resends_the_sticky_setup() {
        let config = Config::default();

        let listening = resend_setup(false, &config, true, None).expect("setup is re-sent");
        assert_eq!(listening.frames[0]["type"], "config.update");
        assert_eq!(
            listening.frames[0]["config"]["capture_mic"],
            config.voice.capture_mic
        );
        assert_eq!(listening.frames[1]["type"], "voice.start");
        assert_eq!(listening.frames[1]["language"], "en");
        assert!(listening.workspace_full);

        // Not listening: config only, but the workspace is still re-sent.
        let quiet = resend_setup(false, &config, false, None).expect("setup is re-sent");
        assert_eq!(quiet.frames.len(), 1);
        assert_eq!(quiet.frames[0]["type"], "config.update");
        assert!(quiet.workspace_full);

        // An active meeting is re-identified before the re-sent voice.start,
        // so a fresh server session keeps the same cloud meeting id.
        let start = MeetingStart {
            meeting_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            folder_id: None,
            title: "Quick",
            source_app: "",
            mode: MeetingMode::Assist.as_str(),
            memory: true,
        };
        let again = resend_setup(false, &config, true, Some(&start)).expect("setup");
        let types: Vec<&str> = again
            .frames
            .iter()
            .map(|frame| frame["type"].as_str().unwrap())
            .collect();
        assert_eq!(types, vec!["config.update", "meeting.start", "voice.start"]);
        assert_eq!(
            again.frames[1]["meeting_id"],
            "3f2504e0-4f89-41d3-9a0c-0305e82c3301"
        );
    }

    #[test]
    fn resumed_session_resends_nothing() {
        let config = Config::default();
        assert!(resend_setup(true, &config, true, None).is_none());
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
            outbound.on_connected(Some(&*backend), true, &Config::default(), false, None);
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

        outbound.on_connected(Some(&*backend), true, &Config::default(), false, None);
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
            outbound.on_connected(Some(&*backend), false, &Config::default(), false, None);
        assert!(workspace_full);

        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "workspace.clear");
        assert_eq!(frames[0]["id"], "ws-1");
        assert_eq!(frames[1]["type"], "config.update");
    }

    #[test]
    fn a_changed_answer_style_is_pushed_as_a_new_config_update() {
        let (recorder, backend) = fake_backend();
        let outbound = Outbound::default();

        let mut config = Config::default();
        outbound.send_config_update(Some(&*backend), true, mapping::config_update_frame(&config));
        assert_eq!(recorder.frames().len(), 1);
        assert_eq!(recorder.frames()[0]["config"]["answer_style"], "bullets");

        // Re-sending an unchanged config is a no-op (deduplicated).
        outbound.send_config_update(Some(&*backend), true, mapping::config_update_frame(&config));
        assert_eq!(recorder.frames().len(), 1);

        // A mid-meeting change to the answer style is pushed with the rest.
        config.voice.answer_style = "paragraph".to_owned();
        outbound.send_config_update(Some(&*backend), true, mapping::config_update_frame(&config));
        let frames = recorder.frames();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1]["type"], "config.update");
        assert_eq!(frames[1]["config"]["answer_style"], "paragraph");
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
                "dir",
                mapping::WorkspaceSource::Manual,
                &foxai_capture::WorkspaceDelta {
                    full: true,
                    ..foxai_capture::WorkspaceDelta::default()
                },
            )
            .expect("frame"),
        );

        outbound.on_connected(Some(&*backend), true, &Config::default(), false, None);
        assert!(
            recorder.frames().is_empty(),
            "superseded clears are not replayed"
        );
    }

    #[test]
    fn project_tree_payload_carries_the_changed_paths() {
        let tree = WorkspaceTree {
            active: true,
            name: "demo".to_owned(),
            root: "/demo".to_owned(),
            files: vec!["a.py".to_owned(), "b.py".to_owned()],
            changed: vec!["a.py".to_owned()],
            active_file: "b.py".to_owned(),
            active_line: 3,
            editor: "vscode".to_owned(),
        };
        let value = serde_json::to_value(&tree).expect("serialize");
        assert_eq!(value["changed"], serde_json::json!(["a.py"]));
        assert_eq!(value["activeFile"], "b.py");
        assert_eq!(value["activeLine"], 3);
    }

    fn empty_meeting() -> Meeting {
        Meeting {
            id: "m1".to_owned(),
            title: "Test".to_owned(),
            folder: "f-test".to_owned(),
            created: 0,
            ended: None,
            transcript: Vec::new(),
            answers: Vec::new(),
            topics: Vec::new(),
            mode: crate::mapping::MeetingMode::Assist,
            mode_changes: Vec::new(),
            views: std::collections::BTreeMap::new(),
            cloud_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned()),
            cloud_started: false,
        }
    }

    fn folder(auto: bool, memory: bool, cloud_id: Option<&str>) -> Folder {
        Folder {
            id: "f-test".to_owned(),
            name: "Work".to_owned(),
            auto,
            cloud_id: cloud_id.map(str::to_owned),
            memory,
            created: 0,
        }
    }

    #[test]
    fn meeting_start_plan_uses_the_configured_defaults() {
        // Quick meetings default to assist and memory on, no notice.
        let quick = plan_meeting_start(None, false, ModeDefaults::default());
        assert_eq!(quick.mode, MeetingMode::Assist);
        assert!(quick.memory);
        assert!(quick.folder_cloud.is_none());
        assert!(!quick.notice);

        // A synced named folder defaults to assist and points at its cloud id.
        let named = folder(false, true, Some("3f2504e0-4f89-41d3-9a0c-0305e82c3302"));
        let plan = plan_meeting_start(Some(&named), true, ModeDefaults::default());
        assert_eq!(plan.mode, MeetingMode::Assist);
        assert!(plan.memory);
        assert_eq!(
            plan.folder_cloud.as_deref(),
            Some("3f2504e0-4f89-41d3-9a0c-0305e82c3302")
        );
        assert!(!plan.notice);

        // Settings can reverse both defaults.
        let reversed = ModeDefaults {
            quick: MeetingMode::Notes,
            folder: MeetingMode::Notes,
        };
        assert_eq!(
            plan_meeting_start(None, false, reversed).mode,
            MeetingMode::Notes
        );
        assert_eq!(
            plan_meeting_start(Some(&named), true, reversed).mode,
            MeetingMode::Notes
        );
    }

    #[test]
    fn every_meeting_is_assist_whatever_the_config_says() {
        let mut config = Config::default();
        assert_eq!(
            ModeDefaults::from_config(&config),
            ModeDefaults {
                quick: MeetingMode::Assist,
                folder: MeetingMode::Assist
            }
        );
        // The old keys no longer pick Notes: every meeting is Assist.
        config.meeting.quick_mode = "notes".to_owned();
        config.meeting.folder_mode = "notes".to_owned();
        let defaults = ModeDefaults::from_config(&config);
        assert_eq!(defaults.quick, MeetingMode::Assist);
        assert_eq!(defaults.folder, MeetingMode::Assist);
        // Unknown values are safe and fall back to Assist.
        config.meeting.quick_mode = "live".to_owned();
        assert_eq!(
            ModeDefaults::from_config(&config).quick,
            MeetingMode::Assist
        );
    }

    #[test]
    fn listen_action_decides_listen_quick_or_prompt() {
        // An active meeting always just listens, whatever the settings are.
        assert_eq!(listen_action(true, false, true), ListenAction::Listen);
        assert_eq!(listen_action(true, true, false), ListenAction::Listen);

        // No meeting, asking on: the first request shows the chooser.
        assert_eq!(listen_action(false, false, true), ListenAction::Prompt);
        // A second request while the chooser is up takes the quick path.
        assert_eq!(listen_action(false, true, true), ListenAction::QuickMeeting);

        // Asking off restores the immediate quick meeting.
        assert_eq!(
            listen_action(false, false, false),
            ListenAction::QuickMeeting
        );
        assert_eq!(
            listen_action(false, true, false),
            ListenAction::QuickMeeting
        );
    }

    #[test]
    fn the_signed_out_card_is_raised_only_on_the_transition() {
        // Signed in: the signed-out card never comes up.
        assert!(!signed_out_prompt_needed(true, false));
        assert!(!signed_out_prompt_needed(true, true));

        // The first signed-out pass raises it...
        assert!(signed_out_prompt_needed(false, false));
        // ...and later passes leave a hidden overlay hidden. The caller clears
        // `already_shown` on a signed-in pass, so a fresh sign-out raises it
        // again.
        assert!(!signed_out_prompt_needed(false, true));
    }

    #[test]
    fn an_unreadable_store_keeps_the_state_instead_of_signing_out() {
        // Signed in: connect.
        assert_eq!(account_action(LoginState::SignedIn), AccountAction::Connect);
        // Readable and empty: show the signed-out card.
        assert_eq!(
            account_action(LoginState::SignedOut),
            AccountAction::SignedOut
        );
        // Unreadable: keep whatever is on screen (never treat it as a sign-out).
        assert_eq!(
            account_action(LoginState::Unknown),
            AccountAction::KeepState
        );
    }

    #[test]
    fn the_first_run_notice_gates_only_memory_on_folder_meetings() {
        let named = folder(false, true, None);
        let defaults = ModeDefaults::default();
        // Not acknowledged yet: the folder meeting waits for "I understand".
        assert!(plan_meeting_start(Some(&named), false, defaults).notice);
        // Acknowledged once: no more notice.
        assert!(!plan_meeting_start(Some(&named), true, defaults).notice);
        // Memory off stores no content, so it needs no notice and sends
        // `memory: false` (no cloud ingest for the session).
        let off = folder(false, false, None);
        let plan = plan_meeting_start(Some(&off), false, defaults);
        assert!(!plan.notice);
        assert!(!plan.memory);
        // An auto folder (quick) never asks for the folder notice.
        assert!(!plan_meeting_start(Some(&folder(true, true, None)), false, defaults).notice);
    }

    #[test]
    fn mode_echoes_record_timestamped_transitions_once() {
        let mut meeting = empty_meeting();
        let mut sources = std::collections::BTreeMap::new();
        let notes = ServerFrame::from_value(serde_json::json!({
            "type": "meeting.mode", "mode": "notes", "id": null
        }));
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &notes,
            5_000
        ));
        assert_eq!(meeting.mode, MeetingMode::Notes);
        assert_eq!(meeting.mode_changes.len(), 1);
        assert_eq!(meeting.mode_changes[0].mode, MeetingMode::Notes);
        assert_eq!(meeting.mode_changes[0].at, 5_000);

        // The server repeating the same mode changes nothing.
        assert!(!apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &notes,
            6_000
        ));
        assert_eq!(meeting.mode_changes.len(), 1);

        let assist = ServerFrame::from_value(serde_json::json!({
            "type": "meeting.mode", "mode": "assist"
        }));
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &assist,
            7_000
        ));
        assert_eq!(meeting.mode, MeetingMode::Assist);
        assert_eq!(meeting.mode_changes.len(), 2);
        assert_eq!(meeting.mode_changes[1].at, 7_000);
    }

    #[test]
    fn meeting_frames_fill_transcript_answers_and_topics() {
        let mut meeting = empty_meeting();
        let mut sources = std::collections::BTreeMap::new();
        let now = 1_000;

        // Partials are not saved (only completed turns are); the final segment
        // updates the turn.
        assert!(!apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "transcript.partial", "turn_id": "t1", "text": "hel"
            })),
            now,
        ));
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "transcript.segment", "turn_id": "t1", "text": "hello"
            })),
            now + 1,
        ));
        assert_eq!(meeting.transcript.len(), 1);
        assert_eq!(meeting.transcript[0].text, "hello");

        // The spoken answer is stored under its turn and view.
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t1", "text": "Hi there"
            })),
            now + 2,
        ));
        assert_eq!(meeting.answers.len(), 1);
        assert_eq!(meeting.answers[0].view, "say");

        // A window answer keeps the tab recorded by window.start.
        apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "window.start", "window": "primary", "turn_id": "t2", "view": "code"
            })),
            now + 3,
        );
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "window.done", "window": "primary", "turn_id": "t2",
                "markdown": "```python\nprint(1)\n```"
            })),
            now + 4,
        ));
        assert_eq!(meeting.answers[1].view, "code");

        // Topics are recorded once per distinct title.
        for title in ["Design", "Design", "Trade-offs"] {
            apply_meeting_frame(
                &mut meeting,
                &mut sources,
                &ServerFrame::from_value(serde_json::json!({
                    "type": "topic", "title": title
                })),
                now,
            );
        }
        assert_eq!(meeting.topics, vec!["Design", "Trade-offs"]);
    }

    #[test]
    fn memory_used_attaches_sources_before_and_after_the_answer() {
        let mut meeting = empty_meeting();
        let mut sources = std::collections::BTreeMap::new();

        // A `memory.used` frame that arrives before the answer is remembered and
        // copied onto the answer when it is written.
        assert!(!apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "memory.used", "turn_id": "t1", "count": 2,
                "titles": ["Weekly sync", "Kickoff"], "dates": ["2026-01-02", ""]
            })),
            1_000,
        ));
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t1", "text": "From memory"
            })),
            1_100,
        ));
        assert_eq!(meeting.answers[0].sources.len(), 2);
        assert_eq!(meeting.answers[0].sources[0].title, "Weekly sync");

        // A frame that arrives after the answer updates it in place.
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t2", "text": "General"
            })),
            1_200,
        ));
        assert!(meeting.answers[1].sources.is_empty());
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "memory.used", "turn_id": "t2", "count": 1,
                "titles": ["Daily"], "dates": []
            })),
            1_300,
        ));
        assert_eq!(meeting.answers[1].sources.len(), 1);
        assert_eq!(meeting.answers[1].sources[0].title, "Daily");
    }

    #[test]
    fn answer_confidence_is_persisted_and_cleared() {
        let mut meeting = empty_meeting();
        let mut sources = std::collections::BTreeMap::new();

        // A confident spoken answer stores no marker.
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t1", "text": "Sure"
            })),
            1_000,
        ));
        assert_eq!(meeting.answers[0].confidence, None);

        // A low-confidence answer keeps the marker.
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t2", "text": "Maybe",
                "confidence": "low"
            })),
            1_100,
        ));
        assert_eq!(meeting.answers[1].confidence.as_deref(), Some("low"));

        // A window answer carries it too.
        apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "window.start", "window": "primary", "turn_id": "t3", "view": "qa"
            })),
            1_200,
        );
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "window.done", "window": "primary", "turn_id": "t3",
                "markdown": "Maybe", "confidence": "low"
            })),
            1_300,
        ));
        assert_eq!(meeting.answers[2].confidence.as_deref(), Some("low"));

        // Repeating the same answer changes nothing; a text update keeps the
        // marker in step.
        assert!(!apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t2", "text": "Maybe",
                "confidence": "low"
            })),
            1_400,
        ));
        assert!(apply_meeting_frame(
            &mut meeting,
            &mut sources,
            &ServerFrame::from_value(serde_json::json!({
                "type": "chat.answer.done", "turn_id": "t2", "text": "Maybe now"
            })),
            1_500,
        ));
        assert_eq!(meeting.answers[1].confidence, None);
    }

    #[test]
    fn folder_names_and_home_shortening_are_display_ready() {
        assert_eq!(folder_name("/Users/me/Code/my-project"), "my-project");
        assert_eq!(folder_name("/"), "/");
        let home = dirs::home_dir().expect("home");
        let path = home.join("Code").join("x");
        let shortened = shorten_home(&path.to_string_lossy());
        // The platform separator is kept: `~/Code/x` on macOS, `~\\Code\\x` on Windows.
        let sep = std::path::MAIN_SEPARATOR;
        assert!(shortened.starts_with(&format!("~{sep}")), "got {shortened}");
        assert!(
            shortened.ends_with(&format!("Code{sep}x")),
            "got {shortened}"
        );
        assert_eq!(shorten_home("/opt/other"), "/opt/other");
    }

    #[test]
    fn coding_topics_trigger_and_others_do_not() {
        for title in [
            "Refactoring the API",
            "System design",
            "Fix the bug",
            "Database schema",
            "Code review",
        ] {
            assert!(is_coding_topic(title), "{title} should trigger detection");
        }
        for title in [
            "Salary expectations",
            "Tell me about yourself",
            "Company culture",
            "",
        ] {
            assert!(!is_coding_topic(title), "{title} should not trigger");
        }
    }

    #[test]
    fn active_files_are_made_relative_to_the_folder() {
        assert_eq!(
            relative_to_folder("/Users/me/api", "src/api/list.py"),
            "src/api/list.py"
        );
        assert_eq!(
            relative_to_folder("/Users/me/api", "/Users/me/api/src/list.py"),
            "src/list.py"
        );
        // A file outside the project never leaks its directory.
        assert_eq!(
            relative_to_folder("/Users/me/api", "/Users/me/secret/keys.txt"),
            "keys.txt"
        );
        // Outside the project on Windows too, and a sibling folder is outside.
        assert_eq!(
            relative_to_folder("C:/code/api", "D:\\keys\\id.txt"),
            "id.txt"
        );
        assert_eq!(
            relative_to_folder("/Users/me/api", "/Users/me/api2/x.py"),
            "x.py"
        );
        assert_eq!(
            relative_to_folder("/Users/me/api", "//host/share/a.txt"),
            "a.txt"
        );
        // Windows separators are normalised.
        assert_eq!(
            relative_to_folder("C:/code/api", "src\\app.rs"),
            "src/app.rs"
        );
        assert_eq!(relative_to_folder("/Users/me/api", ""), "");
    }

    #[test]
    fn excluded_app_names_match_case_insensitively() {
        assert!(app_matches("1Password", "1Password 7"));
        assert!(app_matches("  slack ", "Slack"));
        assert!(!app_matches("slack", "Safari"));
        assert!(!app_matches("", "Safari"));
    }

    #[test]
    fn connect_sources_use_the_telemetry_words() {
        assert_eq!(ConnectSource::Editor.as_str(), "editor");
        assert_eq!(ConnectSource::Series.as_str(), "series");
        assert_eq!(ConnectSource::Screen.as_str(), "screen");
        assert_eq!(ConnectSource::Manual.as_str(), "manual");
    }

    #[test]
    fn detection_sources_map_to_wire_values() {
        assert_eq!(
            candidate_source_str(foxai_capture::CandidateSource::Editor),
            "editor"
        );
        assert_eq!(
            candidate_source_str(foxai_capture::CandidateSource::Terminal),
            "terminal"
        );
        assert_eq!(
            candidate_source_str(foxai_capture::CandidateSource::RecentRepo),
            "recent_repo"
        );
    }

    #[test]
    fn project_paths_stay_inside_the_folder() {
        assert_eq!(
            project_relative_path("src/app.py"),
            Ok("src/app.py".to_owned())
        );
        assert_eq!(
            project_relative_path("  src\\app.py "),
            Ok("src/app.py".to_owned())
        );
        assert_eq!(
            project_relative_path(""),
            Err("Choose a file first.".to_owned())
        );
        for outside in ["/etc/passwd", "../secrets.py", "src/../../x.py", ".."] {
            assert_eq!(
                project_relative_path(outside),
                Err("That file is outside the project.".to_owned()),
                "{outside} must be refused"
            );
        }
    }

    #[test]
    fn the_preview_is_capped_by_lines_and_bytes() {
        let short = "one\ntwo\n";
        assert_eq!(preview_text(short), (short.to_owned(), false));

        let long = "x\n".repeat(PROJECT_PREVIEW_MAX_LINES + 5);
        let (text, truncated) = preview_text(&long);
        assert!(truncated);
        assert_eq!(text.matches('\n').count(), PROJECT_PREVIEW_MAX_LINES);
        assert!(!text.ends_with('x'));

        let big = "y".repeat(PROJECT_PREVIEW_MAX_BYTES + 1);
        let (text, truncated) = preview_text(&big);
        assert!(truncated);
        assert_eq!(text.len(), PROJECT_PREVIEW_MAX_BYTES);

        // A multi-byte character on the boundary is never split.
        let mut multibyte = "é".repeat(PROJECT_PREVIEW_MAX_BYTES / 2 + 1);
        multibyte.push('z');
        let (text, truncated) = preview_text(&multibyte);
        assert!(truncated);
        assert_eq!(text.len(), PROJECT_PREVIEW_MAX_BYTES);
        assert_eq!(text.chars().count(), PROJECT_PREVIEW_MAX_BYTES / 2);
    }

    #[test]
    fn preview_languages_match_the_highlighter() {
        assert_eq!(language_for_path("src/app.py"), "python");
        assert_eq!(language_for_path("src/app.tsx"), "typescript");
        assert_eq!(language_for_path("src/app.rs"), "rust");
        assert_eq!(language_for_path("deploy/setup.sh"), "bash");
        assert_eq!(language_for_path("README"), "text");
        assert_eq!(language_for_path("data.bin"), "text");
    }
}
