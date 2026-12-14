//! Pure mappings between app state and the C3 client frames.
//!
//! Everything here is a plain function of its arguments (no filesystem, network
//! or windows), so the wire format is unit tested directly. The runtime in
//! [`crate::session`] turns these values into sends.
//!
//! Covered here:
//! - `config.toml` -> `config.update` with only the C3 allowlist (C3 "Removed
//!   from the client side").
//! - a résumé/profile file -> `profile.set` (C3 "Profile and résumé").
//! - [`WorkspaceDelta`] -> `workspace.sync` (C3 "Workspace sync").
//! - manual/automatic screenshots -> `screenshot.add` / `error.capture`.
//!
//! A fatal realtime reason becomes an overlay card in [`crate::overlay`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use foxai_capture::WorkspaceDelta;
use foxai_core::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Largest résumé/profile file accepted by C3 (2 MB decoded).
pub const MAX_PROFILE_BYTES: usize = 2 * 1024 * 1024;

/// The keys C3 still accepts in `config.update` that `config.toml` can supply.
///
/// Anything outside this list (API keys, model choice, local paths, provider
/// settings) is ignored and logged by the server, so the client never sends it.
pub const CONFIG_UPDATE_KEYS: &[&str] = &[
    "capture_mic",
    "programming_language",
    "auto_screenshot",
    "answer_style",
    "stt_keyterms",
];

/// Build the `config.update` frame from the typed configuration.
///
/// Only [`CONFIG_UPDATE_KEYS`] are included; secrets and local paths never are.
pub fn config_update_frame(config: &Config) -> Value {
    json!({
        "type": "config.update",
        "id": next_id("config"),
        "config": {
            "capture_mic": config.voice.capture_mic,
            "programming_language": config.voice.programming_language,
            "auto_screenshot": config.voice.auto_screenshot,
            "answer_style": config.voice.answer_style,
            "stt_keyterms": config.voice.stt_keyterms,
        },
    })
}

/// The MIME type for a résumé/profile file, by extension (C3).
///
/// `.json` is a valid profile attachment but not a résumé, so it only maps to
/// `application/json` for `kind == "profile"`.
pub fn mime_from_extension(path: &Path, kind: &str) -> &'static str {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "txt" => "text/plain",
        "json" if kind == "profile" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Build a `profile.set` frame, or `None` when the file is over the C3 limit.
pub fn profile_set_frame(kind: &str, path: &Path, bytes: &[u8]) -> Option<Value> {
    if bytes.len() > MAX_PROFILE_BYTES {
        return None;
    }
    let filename = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let id = path.to_string_lossy();
    Some(json!({
        "type": "profile.set",
        "id": id,
        "kind": kind,
        "filename": filename,
        "mime_type": mime_from_extension(path, kind),
        "data_b64": BASE64.encode(bytes),
    }))
}

/// Why a configured profile file produced no frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSkip {
    /// The path is empty; nothing to attach.
    NotConfigured,
    /// The extension is not one C3 accepts for this `kind`.
    UnsupportedType,
    /// The file could not be read (missing, permission, …).
    Unreadable,
    /// The file is larger than [`MAX_PROFILE_BYTES`].
    TooLarge,
}

/// True when C3 accepts a file with this extension for `kind` (C3 "Profile and
/// résumé"): a résumé is `.pdf`, `.md` or `.txt`; a profile also accepts
/// `.json`. Sending any other type makes the server reject the frame.
pub fn is_supported_profile_type(kind: &str, path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "pdf" | "md" | "txt" => true,
        "json" => kind == "profile",
        _ => false,
    }
}

/// Read a résumé/profile file and build its `profile.set` frame.
///
/// Returns the reason when nothing should be sent so the caller can log it.
pub fn load_profile(kind: &str, path: &Path) -> Result<Value, ProfileSkip> {
    if path.as_os_str().is_empty() {
        return Err(ProfileSkip::NotConfigured);
    }
    if !is_supported_profile_type(kind, path) {
        return Err(ProfileSkip::UnsupportedType);
    }
    let metadata = std::fs::metadata(path).map_err(|_| ProfileSkip::Unreadable)?;
    if metadata.len() > MAX_PROFILE_BYTES as u64 {
        return Err(ProfileSkip::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|_| ProfileSkip::Unreadable)?;
    profile_set_frame(kind, path, &bytes).ok_or(ProfileSkip::TooLarge)
}

/// Build a `screenshot.add` frame from PNG bytes.
///
/// `mode` is `"new"` for a fresh thread or `"continue"` to append to the
/// current screenshot thread. `prompt`/`turn_id` are included when present
/// (automatic captures answer a specific server turn).
pub fn screenshot_add_frame(
    mode: &str,
    png: &[u8],
    prompt: Option<&str>,
    turn_id: Option<&str>,
) -> Value {
    screenshot_add_frame_with_source(mode, png, prompt, turn_id, None)
}

/// Build a `screenshot.add` frame with an optional `source` marker.
///
/// `source: "auto_coach"` (C14 §6) tells the server the capture came from the
/// on-device change detector, so it does not treat it as a question.
pub fn screenshot_add_frame_with_source(
    mode: &str,
    png: &[u8],
    prompt: Option<&str>,
    turn_id: Option<&str>,
    source: Option<&str>,
) -> Value {
    let mut frame = json!({
        "type": "screenshot.add",
        "id": next_id("shot"),
        "skill": "dsa",
        "mode": mode,
        "mime_type": "image/png",
        "image_b64": BASE64.encode(png),
    });
    if let Some(object) = frame.as_object_mut() {
        if let Some(prompt) = prompt {
            object.insert("prompt".to_owned(), Value::from(prompt));
        }
        if let Some(turn_id) = turn_id {
            object.insert("turn_id".to_owned(), Value::from(turn_id));
        }
        if let Some(source) = source {
            object.insert("source".to_owned(), Value::from(source));
        }
    }
    frame
}

/// `board.select`: the user picked a board tab (C13).
pub fn board_select_frame(id: &str, board: &str) -> Value {
    json!({ "type": "board.select", "id": id, "board": board })
}

/// `board.focus`: the user clicked a block (C13); an empty block clears it.
pub fn board_focus_frame(id: &str, block: &str) -> Value {
    json!({ "type": "board.focus", "id": id, "block": block })
}

/// `panel.restore`: make an archived panel item the current panel again (C15).
///
/// `item` is the archive item id from `panel.history`; `id` is this
/// request's own id, which the server echoes in its `ack`.
pub fn panel_restore_frame(item: &str) -> Value {
    json!({ "type": "panel.restore", "id": format!("restore-{item}"), "item": item })
}

/// The editor family the open-file URL should use, from an app owner name.
///
/// Unknown editors fall back to VS Code, which every supported editor family
/// except JetBrains accepts; JetBrains IDEs open through their `idea://` URL.
pub fn editor_kind(app: &str) -> &'static str {
    let app = app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return "vscode";
    }
    if app.contains("cursor") {
        return "cursor";
    }
    if app.contains("windsurf") {
        return "windsurf";
    }
    if app.contains("zed") {
        return "zed";
    }
    if app.contains("xcode") {
        return "xcode";
    }
    if [
        "intellij",
        "pycharm",
        "webstorm",
        "goland",
        "clion",
        "rubymine",
        "phpstorm",
        "rider",
        "appcode",
        "android studio",
        "jetbrains",
    ]
    .iter()
    .any(|ide| app.contains(ide))
    {
        return "idea";
    }
    "vscode"
}

/// Percent-encode a path for an editor URL, keeping `/` and Windows `:`.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if keep {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The editor URL for opening `path` at `line` (0 for no line).
///
/// `editor` is [`editor_kind`]'s value (`vscode`, `cursor`, `windsurf`, `zed`,
/// `xcode` or `idea`). Nothing is written: the URL only asks the editor to show
/// the file.
pub fn editor_open_url(editor: &str, path: &str, line: u32) -> String {
    // `std::fs::canonicalize` prefixes Windows paths with `\\?\`; strip it and
    // use forward slashes so the URL is the same shape on every platform.
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('\\', "/");
    let encoded = encode_path(&path);
    // `vscode://file/<path>` treats the segment after the scheme as the host,
    // so an absolute Unix path must lose its leading slash there; JetBrains
    // keeps it because it is a `file=` query value.
    let file = encoded.trim_start_matches('/');
    let line = line.to_string();
    match editor {
        "cursor" => {
            if line == "0" {
                format!("cursor://file/{file}")
            } else {
                format!("cursor://file/{file}:{line}")
            }
        }
        "windsurf" => {
            if line == "0" {
                format!("windsurf://file/{file}")
            } else {
                format!("windsurf://file/{file}:{line}")
            }
        }
        "zed" => {
            if line == "0" {
                format!("zed://file/{file}")
            } else {
                format!("zed://file/{file}:{line}")
            }
        }
        "idea" => {
            if line == "0" {
                format!("idea://open?file={encoded}")
            } else {
                format!("idea://open?file={encoded}&line={line}")
            }
        }
        // Xcode has no line-addressed URL scheme that is worth guessing, so it
        // opens through the default (`vscode://`) handler like an unknown app.
        _ => {
            if line == "0" {
                format!("vscode://file/{file}")
            } else {
                format!("vscode://file/{file}:{line}")
            }
        }
    }
}

/// `workspace.active_file`: the file the editor shows (C14 §3).
///
/// `line` is only included when the window title named one.
pub fn workspace_active_file_frame(id: &str, path: &str, line: Option<u32>) -> Value {
    let mut frame = json!({
        "type": "workspace.active_file",
        "id": id,
        "path": path,
    });
    if let Some(line) = line {
        frame["line"] = Value::from(line);
    }
    frame
}

/// `workspace.git`: the connected folder's git state (C14 §3).
///
/// `status` is the parsed `git status --porcelain=v2` file list; `diff` is the
/// unified diff against HEAD, already capped by the caller.
pub fn workspace_git_frame(
    id: &str,
    branch: &str,
    head: &str,
    status: &[crate::git::GitStatusEntry],
    diff: &str,
) -> Value {
    let status: Vec<Value> = status
        .iter()
        .map(|entry| {
            json!({
                "path": entry.path,
                "state": entry.state,
            })
        })
        .collect();
    json!({
        "type": "workspace.git",
        "id": id,
        "branch": branch,
        "head": head,
        "status": status,
        "diff": diff,
    })
}

/// Build an `error.capture` frame from PNG bytes.
pub fn error_capture_frame(png: &[u8]) -> Value {
    json!({
        "type": "error.capture",
        "id": next_id("error"),
        "mime_type": "image/png",
        "image_b64": BASE64.encode(png),
    })
}

/// `session.reset`: stop generation and wipe the voice memory (C3 client frames).
pub fn session_reset_frame() -> Value {
    json!({ "type": "session.reset", "id": next_id("reset") })
}

/// `window.undo`: undo the last answer in the primary window.
pub fn window_undo_frame() -> Value {
    json!({ "type": "window.undo", "id": next_id("undo") })
}

/// `window.project_view`: page through a multi-file project answer.
pub fn project_view_frame(command: &str) -> Value {
    json!({ "type": "window.project_view", "id": next_id("view"), "command": command })
}

/// `voice.start`: begin listening to the other side of the call.
///
/// `language` is the ISO-639-1 code the user speaks (`"en"`, `"hi"`, …) or
/// `"auto"` to let the server detect it. An empty value omits the field so the
/// server applies its own default (`"en"`).
pub fn voice_start_frame(language: &str) -> Value {
    let mut frame = json!({ "type": "voice.start", "id": next_id("voice") });
    let language = language.trim();
    if !language.is_empty() {
        frame["language"] = Value::from(language);
    }
    frame
}

/// Meeting mode for a Quick (interview assistant) meeting.
pub const MODE_ASSIST: &str = "assist";
/// Meeting mode for a Series (recurring meetings) meeting.
pub const MODE_NOTES: &str = "notes";

/// A live meeting's mode (fox-realtime "Notes and Assist modes").
///
/// The server echoes the authoritative mode after a `meeting.mode` switch; the
/// app stores the echo, never the requested value, in the local meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MeetingMode {
    /// Live answers, routing, screenshots and folder memory.
    #[default]
    Assist,
    /// Transcribe-only: no answers, captures or topic pages beyond the topic.
    Notes,
}

impl MeetingMode {
    /// The wire/config string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assist => MODE_ASSIST,
            Self::Notes => MODE_NOTES,
        }
    }

    /// Parse a mode string; unknown values fall back to Assist so a newer
    /// server cannot put the app in an undefined state.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            MODE_NOTES => Self::Notes,
            _ => Self::Assist,
        }
    }

    /// The other mode.
    pub fn toggled(self) -> Self {
        match self {
            Self::Assist => Self::Notes,
            Self::Notes => Self::Assist,
        }
    }

    /// The user-facing name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Assist => "Assist",
            Self::Notes => "Notes",
        }
    }
}

/// Everything `meeting.start` carries (fox-realtime protocol, C9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingStart<'a> {
    /// Cloud meeting UUID; `None` lets the server mint one at `voice.start`.
    pub meeting_id: Option<&'a str>,
    /// Cloud folder UUID, when the folder was synced already.
    pub folder_id: Option<&'a str>,
    /// Title shown by the app.
    pub title: &'a str,
    /// Detected call app (`zoom`, …), empty when the meeting was started by hand.
    pub source_app: &'a str,
    /// `"assist"` for Quick meetings, `"notes"` for Series meetings.
    pub mode: &'a str,
    /// Per-folder memory; `false` disables all C9 ingest for the session.
    pub memory: bool,
}

/// Build the `meeting.start` frame. It must be sent before `voice.start` so
/// the server can attach the first turn to the right meeting and folder.
pub fn meeting_start_frame(start: &MeetingStart<'_>) -> Value {
    json!({
        "type": "meeting.start",
        "id": next_id("meeting"),
        "meeting_id": start.meeting_id,
        "folder_id": start.folder_id,
        "title": start.title,
        "source_app": start.source_app,
        "mode": start.mode,
        "memory": start.memory,
    })
}

/// `meeting.end`: finish the cloud meeting and flush pending events.
pub fn meeting_end_frame() -> Value {
    json!({ "type": "meeting.end", "id": next_id("meeting") })
}

/// `meeting.mode`: switch the live session between Notes and Assist.
///
/// `id` is the request id the server acks; the authoritative mode arrives later
/// as a server `meeting.mode` echo carrying `id: null`.
pub fn meeting_mode_frame(mode: MeetingMode, id: &str) -> Value {
    json!({
        "type": "meeting.mode",
        "id": id,
        "mode": mode.as_str(),
    })
}

/// `chat.ask`: a typed question (the same answer path as a spoken turn).
pub fn chat_ask_frame(id: &str, text: &str) -> Value {
    json!({
        "type": "chat.ask",
        "id": id,
        "text": text,
        "skill": "general",
    })
}

/// The frames a meeting start sends, in order: `meeting.start` first, then
/// `voice.start` when the meeting will listen. A server that ignores
/// `meeting.start` still sees a normal `voice.start`.
pub fn meeting_begin_frames(start: &MeetingStart<'_>, listen: bool, language: &str) -> Vec<Value> {
    let mut frames = vec![meeting_start_frame(start)];
    if listen {
        frames.push(voice_start_frame(language));
    }
    frames
}

/// `voice.stop`: stop listening.
pub fn voice_stop_frame() -> Value {
    json!({ "type": "voice.stop", "id": next_id("voice") })
}

/// `dictation.start`: begin recording the candidate's own microphone.
pub fn dictation_start_frame() -> Value {
    json!({ "type": "dictation.start", "id": next_id("dict") })
}

/// `dictation.stop`: stop recording and transcribe.
pub fn dictation_stop_frame() -> Value {
    json!({ "type": "dictation.stop", "id": next_id("dict") })
}

/// `workspace.clear`: turn project mode's folder off.
///
/// `id` is the request id the server echoes in its `ack` (C3 lists an `id` on
/// every `workspace.*` and `profile.*` client frame).
pub fn workspace_clear_frame(id: &str) -> Value {
    json!({ "type": "workspace.clear", "id": id })
}

/// `profile.clear`: remove a résumé (`resume`) or profile attachment.
///
/// `id` identifies the profile being cleared (the same value
/// [`profile_set_frame`] used), so a single attachment can be removed.
pub fn profile_clear_frame(id: &str, kind: &str) -> Value {
    json!({ "type": "profile.clear", "id": id, "kind": kind })
}

/// Milliseconds since the Unix epoch (0 before 1970 or on clock errors).
pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// The next request id. The server rejects a client frame without one.
fn next_id(prefix: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    request_id(prefix, seq)
}

/// A unique client-frame request id: `<prefix>-<millis>-<seq>`.
pub fn request_id_at(prefix: &str, seq: u64, millis: u64) -> String {
    format!("{prefix}-{millis}-{seq}")
}

/// A unique client-frame request id using the current time.
pub fn request_id(prefix: &str, seq: u64) -> String {
    request_id_at(prefix, seq, now_millis())
}

/// The faint line shown for the candidate's own dictated words, before the
/// backend's answer frames arrive (legacy `formatDictationTranscript`).
pub fn format_dictation_transcript(text: &str) -> String {
    format!("You: {text}")
}

/// Programming languages the `cycle_language` shortcut steps through (the same
/// list as the legacy `cycleCodingLanguage`).
pub const PROGRAMMING_LANGUAGES: &[&str] = &[
    "python",
    "cpp",
    "java",
    "javascript",
    "typescript",
    "rust",
    "c",
];

/// The next programming language after `current`, wrapping around. An unknown
/// current language starts at the first entry, matching the legacy behaviour.
pub fn next_language(current: &str) -> String {
    let index = PROGRAMMING_LANGUAGES
        .iter()
        .position(|language| *language == current)
        .map(|position| (position + 1) % PROGRAMMING_LANGUAGES.len())
        .unwrap_or(0);
    PROGRAMMING_LANGUAGES[index].to_owned()
}

/// Candidate `finalclues-audio-tap` helper paths for the executable's directory, in
/// priority order: next to the binary, then the in-repo dev build.
pub fn helper_candidates(exe_dir: &Path) -> Vec<PathBuf> {
    vec![
        exe_dir.join("finalclues-audio-tap"),
        exe_dir.join("finalclues-audio-tap.exe"),
        exe_dir
            .join("..")
            .join("..")
            .join("native")
            .join("macos-audio-tap")
            .join(".build")
            .join("finalclues-audio-tap"),
    ]
}

/// Resolve the helper path: an explicit `FOXAI_AUDIO_TAP` override wins (even
/// when it does not exist, so errors name it), otherwise the first existing
/// candidate. `exists` is injected so the choice is unit tested.
pub fn resolve_helper_path(
    exe_dir: &Path,
    env: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(path) = env.filter(|path| !path.as_os_str().is_empty()) {
        return Some(path.to_path_buf());
    }
    helper_candidates(exe_dir)
        .into_iter()
        .find(|path| exists(path))
}

/// Where the shared workspace came from (C3 `workspace.sync.source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceSource {
    /// Chosen by the user in Settings or with `fclues config`.
    #[default]
    Manual,
    /// Remembered for the current Series.
    Series,
    /// Found by project detection for this call.
    Detected,
}

impl WorkspaceSource {
    /// The wire value of the `source` field.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Series => "series",
            Self::Detected => "detected",
        }
    }
}

/// Build a `workspace.sync` frame, or `None` when nothing changed.
///
/// `full` replaces the whole workspace (sent on start and folder change);
/// otherwise `upsert`/`delete` are applied against the server's copy. A full
/// sync is emitted even when both lists are empty, so switching to a folder
/// with no source files replaces the server's files.
///
/// `root_name` is the folder name only (never the full path) and `source` says
/// how the folder was chosen, so the server can pick codebase mode. Both are
/// optional additions to C3: a server that does not know them ignores them.
pub fn workspace_sync_frame(
    id: &str,
    root_name: &str,
    source: WorkspaceSource,
    delta: &WorkspaceDelta,
) -> Option<Value> {
    if !delta.full && delta.upsert.is_empty() && delta.delete.is_empty() {
        return None;
    }
    let upsert: Vec<Value> = delta
        .upsert
        .iter()
        .map(|file| {
            json!({
                "path": file.path,
                "text": file.text,
                "mtime": file.mtime,
            })
        })
        .collect();
    Some(json!({
        "type": "workspace.sync",
        "id": id,
        "full": delta.full,
        "root_name": root_name,
        "source": source.as_str(),
        "upsert": upsert,
        "delete": delta.delete,
    }))
}

/// The link shown when a plan or credits limit blocks the session.
///
/// Adding credits happens on the website account page; this is `None` when
/// `account.site_url` is not configured.
pub fn account_url(site_url: &str) -> Option<String> {
    foxai_core::config::account_url(site_url)
}

/// A one-shot guard so at most one screenshot is in flight.
///
/// The server can ask for several `screen.capture` frames while the first
/// capture is still running; only the first is honoured.
#[derive(Debug, Default)]
pub struct CaptureGate(AtomicBool);

impl CaptureGate {
    /// Create an idle gate.
    pub fn new() -> Self {
        Self::default()
    }

    /// Try to take the gate. Returns `false` when a capture is already running.
    pub fn try_begin(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Release the gate.
    pub fn finish(&self) {
        self.0.store(false, Ordering::Release);
    }

    /// True while a capture is running.
    pub fn in_flight(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foxai_capture::WorkspaceFile;
    use std::path::PathBuf;

    #[test]
    fn config_update_only_carries_the_c3_allowlist() {
        let mut config = Config::default();
        config.voice.capture_mic = false;
        config.voice.programming_language = "rust".to_owned();
        config.voice.auto_screenshot = false;
        config.voice.answer_style = "paragraph".to_owned();
        config.voice.stt_keyterms = vec!["Tauri".to_owned(), "Kubernetes".to_owned()];

        let frame = config_update_frame(&config);
        assert_eq!(frame["type"], "config.update");
        assert!(frame["id"].is_string());
        let frame = &frame["config"];
        assert_eq!(frame["capture_mic"], false);
        assert_eq!(frame["programming_language"], "rust");
        assert_eq!(frame["auto_screenshot"], false);
        assert_eq!(frame["answer_style"], "paragraph");
        assert_eq!(frame["stt_keyterms"][0], "Tauri");

        let mut keys: Vec<&str> = frame
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = CONFIG_UPDATE_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected);

        // Secrets and local paths must never appear.
        for forbidden in [
            "openrouter_api_key",
            "deepgram_api_key",
            "resume_path",
            "profile_path",
            "workspace_dir",
            "model",
            "stt_provider",
        ] {
            assert!(frame.get(forbidden).is_none(), "leaked {forbidden}");
        }
    }

    #[test]
    fn mime_types_come_from_the_extension() {
        assert_eq!(
            mime_from_extension(Path::new("a.PDF"), "resume"),
            "application/pdf"
        );
        assert_eq!(
            mime_from_extension(Path::new("notes.md"), "resume"),
            "text/markdown"
        );
        assert_eq!(
            mime_from_extension(Path::new("a.txt"), "profile"),
            "text/plain"
        );
        // `.json` is a profile attachment, not a résumé.
        assert_eq!(
            mime_from_extension(Path::new("me.json"), "profile"),
            "application/json"
        );
        assert_eq!(
            mime_from_extension(Path::new("me.json"), "resume"),
            "application/octet-stream"
        );
        assert_eq!(
            mime_from_extension(Path::new("weird.bin"), "profile"),
            "application/octet-stream"
        );
    }

    #[test]
    fn profile_types_follow_the_contract() {
        // A résumé: .pdf, .md, .txt only.
        assert!(is_supported_profile_type("resume", Path::new("r.pdf")));
        assert!(is_supported_profile_type("resume", Path::new("r.MD")));
        assert!(is_supported_profile_type("resume", Path::new("r.txt")));
        assert!(!is_supported_profile_type("resume", Path::new("r.json")));
        assert!(!is_supported_profile_type("resume", Path::new("r.doc")));
        // A profile also accepts .json.
        assert!(is_supported_profile_type("profile", Path::new("p.json")));
        assert!(!is_supported_profile_type("profile", Path::new("p.exe")));
    }

    #[test]
    fn profile_set_encodes_the_file_and_skips_oversize() {
        let small = profile_set_frame("resume", Path::new("/tmp/resume.pdf"), b"hello")
            .expect("small file accepted");
        assert_eq!(small["type"], "profile.set");
        assert_eq!(small["kind"], "resume");
        assert_eq!(small["filename"], "resume.pdf");
        assert_eq!(small["mime_type"], "application/pdf");
        assert_eq!(small["data_b64"], BASE64.encode(b"hello"));
        assert_eq!(small["id"], "/tmp/resume.pdf");

        let big = vec![0u8; MAX_PROFILE_BYTES + 1];
        assert!(profile_set_frame("profile", Path::new("/tmp/p.txt"), &big).is_none());
    }

    #[test]
    fn load_profile_reports_missing_oversize_and_ok() {
        assert_eq!(
            load_profile("resume", Path::new("")),
            Err(ProfileSkip::NotConfigured)
        );

        // C3 accepts .pdf/.md/.txt for a résumé (plus .json for a profile);
        // anything else is skipped before hitting the filesystem.
        assert_eq!(
            load_profile("resume", Path::new("me.json")),
            Err(ProfileSkip::UnsupportedType)
        );
        assert_eq!(
            load_profile("resume", Path::new("photo.png")),
            Err(ProfileSkip::UnsupportedType)
        );

        let dir = tempfile::TempDir::new().expect("tempdir");
        let missing = dir.path().join("nope.pdf");
        assert_eq!(
            load_profile("resume", &missing),
            Err(ProfileSkip::Unreadable)
        );

        let big = dir.path().join("big.txt");
        std::fs::write(&big, vec![b'a'; MAX_PROFILE_BYTES + 1]).expect("write");
        assert_eq!(load_profile("profile", &big), Err(ProfileSkip::TooLarge));

        let ok = dir.path().join("me.txt");
        std::fs::write(&ok, b"hi").expect("write");
        let frame = load_profile("profile", &ok).expect("frame");
        assert_eq!(frame["data_b64"], BASE64.encode(b"hi"));
        assert_eq!(frame["mime_type"], "text/plain");
    }

    #[test]
    fn screenshot_add_carries_mode_png_and_optional_context() {
        let auto = screenshot_add_frame("new", b"png", Some("look"), Some("t1"));
        assert_eq!(auto["type"], "screenshot.add");
        assert_eq!(auto["mode"], "new");
        assert_eq!(auto["mime_type"], "image/png");
        assert_eq!(auto["image_b64"], BASE64.encode(b"png"));
        assert_eq!(auto["prompt"], "look");
        assert_eq!(auto["turn_id"], "t1");

        let manual = screenshot_add_frame("continue", b"x", None, None);
        assert_eq!(manual["mode"], "continue");
        assert!(manual.get("prompt").is_none());
        assert!(manual.get("turn_id").is_none());
    }

    #[test]
    fn auto_coach_captures_and_board_frames_have_the_expected_shapes() {
        let auto = screenshot_add_frame_with_source("new", b"png", None, None, Some("auto_coach"));
        assert_eq!(auto["type"], "screenshot.add");
        assert_eq!(auto["source"], "auto_coach");
        assert_eq!(auto["mode"], "new");
        assert!(auto.get("prompt").is_none());

        let select = board_select_frame("board-select-1", "b2");
        assert_eq!(select["type"], "board.select");
        assert_eq!(select["id"], "board-select-1");
        assert_eq!(select["board"], "b2");

        let focus = board_focus_frame("board-focus-1", "api");
        assert_eq!(focus["type"], "board.focus");
        assert_eq!(focus["block"], "api");
        // An empty block clears the focus.
        assert_eq!(board_focus_frame("id", "")["block"], "");

        let active = workspace_active_file_frame("a1", "src/app.py", Some(42));
        assert_eq!(active["type"], "workspace.active_file");
        assert_eq!(active["path"], "src/app.py");
        assert_eq!(active["line"], 42);
        assert!(
            workspace_active_file_frame("a2", "src/app.py", None)
                .get("line")
                .is_none()
        );

        let status = vec![crate::git::GitStatusEntry {
            path: "src/app.py".to_owned(),
            state: "modified".to_owned(),
        }];
        let git = workspace_git_frame("g1", "main", "a1b2c3d", &status, "diff --git a b");
        assert_eq!(git["type"], "workspace.git");
        assert_eq!(git["branch"], "main");
        assert_eq!(git["head"], "a1b2c3d");
        assert_eq!(git["status"][0]["path"], "src/app.py");
        assert_eq!(git["status"][0]["state"], "modified");
        assert_eq!(git["diff"], "diff --git a b");
    }

    #[test]
    fn control_frames_have_the_expected_shapes() {
        assert_eq!(session_reset_frame()["type"], "session.reset");
        assert_eq!(window_undo_frame()["type"], "window.undo");
        assert_eq!(project_view_frame("next_file")["command"], "next_file");
        assert_eq!(voice_start_frame("en")["type"], "voice.start");
        assert_eq!(voice_stop_frame()["type"], "voice.stop");
        assert_eq!(dictation_start_frame()["type"], "dictation.start");
        assert_eq!(dictation_stop_frame()["type"], "dictation.stop");
        assert_eq!(error_capture_frame(b"png")["type"], "error.capture");
    }

    #[test]
    fn voice_start_carries_the_spoken_language_unless_empty() {
        let frame = voice_start_frame("hi");
        assert_eq!(frame["type"], "voice.start");
        assert_eq!(frame["language"], "hi");
        // `auto` is passed through so the server can detect the language.
        assert_eq!(voice_start_frame("auto")["language"], "auto");
        // An empty value omits the field so the server keeps its default.
        assert!(voice_start_frame("").get("language").is_none());
        assert!(voice_start_frame("   ").get("language").is_none());
    }

    /// Prints one of each client frame, to check against the server's parser.
    #[test]
    #[ignore = "manual protocol check"]
    fn dump_client_frames() {
        let start = MeetingStart {
            meeting_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            folder_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3302"),
            title: "Daily standup",
            source_app: "zoom",
            mode: MODE_NOTES,
            memory: true,
        };
        for frame in [
            config_update_frame(&Config::default()),
            screenshot_add_frame("new", b"png", Some("look"), Some("t1")),
            error_capture_frame(b"png"),
            session_reset_frame(),
            window_undo_frame(),
            project_view_frame("next_file"),
            meeting_start_frame(&start),
            meeting_end_frame(),
            voice_start_frame("en"),
            voice_stop_frame(),
            dictation_start_frame(),
            dictation_stop_frame(),
            workspace_clear_frame("w"),
            profile_clear_frame("p", "resume"),
            profile_set_frame("resume", Path::new("a.txt"), b"hi").expect("small"),
        ] {
            println!("FRAME {frame}");
        }
    }

    #[test]
    fn meeting_start_frame_carries_the_c9_fields() {
        let start = MeetingStart {
            meeting_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            folder_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3302"),
            title: "Daily standup",
            source_app: "zoom",
            mode: MODE_NOTES,
            memory: true,
        };
        let frame = meeting_start_frame(&start);
        assert_eq!(frame["type"], "meeting.start");
        assert!(frame["id"].as_str().unwrap().starts_with("meeting-"));
        assert_eq!(frame["meeting_id"], "3f2504e0-4f89-41d3-9a0c-0305e82c3301");
        assert_eq!(frame["folder_id"], "3f2504e0-4f89-41d3-9a0c-0305e82c3302");
        assert_eq!(frame["title"], "Daily standup");
        assert_eq!(frame["source_app"], "zoom");
        assert_eq!(frame["mode"], "notes");
        assert_eq!(frame["memory"], true);

        // A quick meeting has no folder yet and uses assist mode; memory off
        // travels as `false` so the server stores nothing for the session.
        let quiet = MeetingStart {
            meeting_id: None,
            folder_id: None,
            title: "Quick",
            source_app: "",
            mode: MODE_ASSIST,
            memory: false,
        };
        let frame = meeting_start_frame(&quiet);
        assert_eq!(frame["meeting_id"], Value::Null);
        assert_eq!(frame["folder_id"], Value::Null);
        assert_eq!(frame["mode"], "assist");
        assert_eq!(frame["source_app"], "");
        assert_eq!(frame["memory"], false);
    }

    #[test]
    fn meeting_start_is_sent_before_voice_start() {
        let start = MeetingStart {
            meeting_id: Some("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
            folder_id: None,
            title: "Quick",
            source_app: "",
            mode: MODE_ASSIST,
            memory: true,
        };
        let frames = meeting_begin_frames(&start, true, "en");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "meeting.start");
        assert_eq!(frames[1]["type"], "voice.start");
        assert_eq!(frames[1]["language"], "en");
        assert!(
            frames[0]["id"].as_str().unwrap().starts_with("meeting-"),
            "meeting.start carries its own request id"
        );
        assert!(
            frames[1]["id"].as_str().unwrap().starts_with("voice-"),
            "voice.start keeps the existing id shape"
        );

        // A meeting that starts without listening sends only meeting.start.
        let frames = meeting_begin_frames(&start, false, "en");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["type"], "meeting.start");
    }

    #[test]
    fn meeting_end_frame_has_an_id() {
        let frame = meeting_end_frame();
        assert_eq!(frame["type"], "meeting.end");
        assert!(frame["id"].as_str().unwrap().starts_with("meeting-"));
    }

    #[test]
    fn meeting_mode_transitions_are_a_two_state_toggle() {
        assert_eq!(MeetingMode::default(), MeetingMode::Assist);
        assert_eq!(MeetingMode::Assist.toggled(), MeetingMode::Notes);
        assert_eq!(MeetingMode::Notes.toggled(), MeetingMode::Assist);
        assert_eq!(MeetingMode::parse(" NOTES "), MeetingMode::Notes);
        assert_eq!(MeetingMode::parse("assist"), MeetingMode::Assist);
        // An unknown future mode is safe: assists rather than panicking.
        assert_eq!(MeetingMode::parse("live"), MeetingMode::Assist);
        assert_eq!(MeetingMode::Notes.as_str(), "notes");
        assert_eq!(MeetingMode::Assist.label(), "Assist");
    }

    #[test]
    fn meeting_mode_frame_encodes_and_parses_with_its_id() {
        let frame = meeting_mode_frame(MeetingMode::Notes, "mode-42");
        assert_eq!(frame["type"], "meeting.mode");
        assert_eq!(frame["mode"], "notes");
        assert_eq!(frame["id"], "mode-42");

        let parsed = crate::frames::ServerFrame::from_value(frame.clone());
        match parsed {
            crate::frames::ServerFrame::MeetingMode(echo) => {
                assert_eq!(echo.mode, "notes");
                assert_eq!(echo.id.as_deref(), Some("mode-42"));
            }
            other => panic!("expected meeting.mode, got {other:?}"),
        }

        // The server echo carries `id: null`; that must parse too.
        let echo = crate::frames::ServerFrame::from_value(json!({
            "type": "meeting.mode", "mode": "assist", "id": null
        }));
        match echo {
            crate::frames::ServerFrame::MeetingMode(echo) => {
                assert_eq!(echo.mode, "assist");
                assert!(echo.id.is_none());
            }
            other => panic!("expected meeting.mode, got {other:?}"),
        }
    }

    #[test]
    fn chat_ask_frame_carries_the_question_and_an_id() {
        let frame = chat_ask_frame("ask-7", "What is a heap?");
        assert_eq!(frame["type"], "chat.ask");
        assert_eq!(frame["id"], "ask-7");
        assert_eq!(frame["text"], "What is a heap?");
        assert_eq!(frame["skill"], "general");
    }

    #[test]
    fn clear_frames_carry_an_id() {
        // C3 lists an `id` on every workspace.* and profile.* client frame.
        let workspace = workspace_clear_frame("req-1");
        assert_eq!(workspace["type"], "workspace.clear");
        assert_eq!(workspace["id"], "req-1");

        let profile = profile_clear_frame("resume-abc", "resume");
        assert_eq!(profile["type"], "profile.clear");
        assert_eq!(profile["id"], "resume-abc");
        assert_eq!(profile["kind"], "resume");
    }

    #[test]
    fn panel_restore_names_the_archive_item() {
        let frame = panel_restore_frame("a3");
        assert_eq!(frame["type"], "panel.restore");
        assert_eq!(frame["id"], "restore-a3");
        assert_eq!(frame["item"], "a3");
    }

    #[test]
    fn editor_urls_match_the_detected_editor() {
        assert_eq!(editor_kind("Code"), "vscode");
        assert_eq!(editor_kind("Visual Studio Code"), "vscode");
        assert_eq!(editor_kind("Cursor"), "cursor");
        assert_eq!(editor_kind("Windsurf"), "windsurf");
        assert_eq!(editor_kind("Zed"), "zed");
        assert_eq!(editor_kind("PyCharm"), "idea");
        assert_eq!(editor_kind("IntelliJ IDEA"), "idea");
        assert_eq!(editor_kind("Notepad"), "vscode");

        assert_eq!(
            editor_open_url("vscode", "/Users/me/My App/src/a.py", 58),
            "vscode://file/Users/me/My%20App/src/a.py:58"
        );
        assert_eq!(
            editor_open_url("cursor", "/Users/me/src/a.py", 0),
            "cursor://file/Users/me/src/a.py"
        );
        assert_eq!(
            editor_open_url("windsurf", "/Users/me/src/a.py", 3),
            "windsurf://file/Users/me/src/a.py:3"
        );
        assert_eq!(
            editor_open_url("idea", "/Users/me/src/a.py", 12),
            "idea://open?file=/Users/me/src/a.py&line=12"
        );
        assert_eq!(
            editor_open_url("idea", "/Users/me/src/a.py", 0),
            "idea://open?file=/Users/me/src/a.py"
        );
        assert_eq!(
            editor_open_url("vscode", r"\\?\C:\Users\me\My App\a.py", 4),
            "vscode://file/C:/Users/me/My%20App/a.py:4"
        );
        // Unknown editors keep the default scheme.
        assert_eq!(
            editor_open_url("xcode", "/Users/me/a.swift", 2),
            "vscode://file/Users/me/a.swift:2"
        );
    }

    #[test]
    fn request_ids_are_unique_and_readable() {
        assert_eq!(
            request_id_at("workspace-clear", 0, 1700000000000),
            "workspace-clear-1700000000000-0"
        );
        assert_eq!(request_id_at("dict", 7, 42), "dict-42-7");
        assert_ne!(request_id_at("dict", 1, 42), request_id_at("dict", 2, 42));
        // The live helper still produces a prefixed, seq-suffixed id.
        let id = request_id("dict", 3);
        assert!(id.starts_with("dict-"), "{id}");
        assert!(id.ends_with("-3"), "{id}");
    }

    #[test]
    fn dictation_transcript_is_prefixed_with_you() {
        assert_eq!(
            format_dictation_transcript("hello there"),
            "You: hello there"
        );
    }

    #[test]
    fn next_language_cycles_and_wraps() {
        assert_eq!(next_language("python"), "cpp");
        assert_eq!(next_language("c"), "python");
        assert_eq!(next_language("rust"), "c");
        // An unknown value (or a fresh install) starts at the first entry.
        assert_eq!(next_language("haskell"), "python");
    }

    #[test]
    fn helper_path_prefers_the_override_then_the_binary_directory() {
        let exe_dir = Path::new("/app/bin");

        let override_path = PathBuf::from("/custom/tap");
        let resolved = resolve_helper_path(exe_dir, Some(&override_path), |_| false);
        assert_eq!(resolved, Some(override_path));

        let candidates = helper_candidates(exe_dir);
        assert_eq!(
            candidates[0],
            PathBuf::from("/app/bin/finalclues-audio-tap")
        );
        assert!(candidates[2].ends_with(PathBuf::from(
            "native/macos-audio-tap/.build/finalclues-audio-tap"
        )));

        let sibling = PathBuf::from("/app/bin/finalclues-audio-tap");
        let resolved = resolve_helper_path(exe_dir, None, |path| path == sibling);
        assert_eq!(resolved, Some(sibling));

        assert_eq!(resolve_helper_path(exe_dir, None, |_| false), None);
    }

    #[test]
    fn workspace_sync_is_built_only_when_something_changed() {
        let empty = WorkspaceDelta::default();
        assert!(workspace_sync_frame("/work", "work", WorkspaceSource::Manual, &empty).is_none());

        // A full sync is sent even when empty: switching to a folder with no
        // source files must replace the server's copy.
        let empty_full = WorkspaceDelta {
            full: true,
            ..WorkspaceDelta::default()
        };
        let frame = workspace_sync_frame("/empty", "empty", WorkspaceSource::Detected, &empty_full)
            .expect("full frame");
        assert_eq!(frame["type"], "workspace.sync");
        assert_eq!(frame["id"], "/empty");
        assert_eq!(frame["full"], true);
        assert_eq!(frame["root_name"], "empty");
        assert_eq!(frame["source"], "detected");
        assert_eq!(frame["upsert"].as_array().map(|v| v.len()), Some(0));
        assert_eq!(frame["delete"].as_array().map(|v| v.len()), Some(0));

        let delta = WorkspaceDelta {
            full: true,
            upsert: vec![WorkspaceFile {
                path: "src/app.py".to_owned(),
                text: "print('hi')".to_owned(),
                mtime: 1.5,
            }],
            delete: vec!["old.py".to_owned()],
        };
        let frame =
            workspace_sync_frame("/work", "work", WorkspaceSource::Series, &delta).expect("frame");
        assert_eq!(frame["type"], "workspace.sync");
        assert_eq!(frame["id"], "/work");
        assert_eq!(frame["full"], true);
        assert_eq!(frame["root_name"], "work");
        assert_eq!(frame["source"], "series");
        assert_eq!(frame["upsert"][0]["path"], "src/app.py");
        assert_eq!(frame["upsert"][0]["text"], "print('hi')");
        assert_eq!(frame["upsert"][0]["mtime"], 1.5);
        assert_eq!(frame["delete"][0], "old.py");
    }

    #[test]
    fn account_url_delegates_to_the_config_helper() {
        assert_eq!(account_url(""), None);
        assert_eq!(
            account_url("https://fox.example"),
            Some("https://fox.example/account/".to_owned())
        );
    }

    #[test]
    fn capture_gate_allows_one_capture_at_a_time() {
        let gate = CaptureGate::new();
        assert!(!gate.in_flight());
        assert!(gate.try_begin());
        assert!(gate.in_flight());
        assert!(!gate.try_begin(), "a second capture is refused");
        gate.finish();
        assert!(!gate.in_flight());
        assert!(gate.try_begin(), "the gate is reusable after finish");
    }
}
