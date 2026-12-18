//! The FinalClues configuration file.
//!
//! `config.toml` holds user preferences only. It is parsed into typed structs
//! for reading, and edited through [`toml_edit`] so that comments and unknown
//! keys written by a newer version of the app survive a `finalclues config set`.
//!
//! Keys are addressed as dotted paths (`voice.capture_mic`) and are checked
//! against the schema in [`KEYS`] before anything is written.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use toml_edit::{DocumentMut, Item, Table, Value};

/// Production fox-api base URL (the contracts' `https://api.<domain>`, with the
/// production domain substituted). Override with `account.api_base_url`.
pub const DEFAULT_API_BASE_URL: &str = "https://api.finalclues.com";
/// Production fox-realtime WebSocket URL (the contracts' `wss://rt.<domain>/ws`).
pub const DEFAULT_REALTIME_URL: &str = "wss://rt.finalclues.com/ws";
/// Base URL that serves `releases/latest.json` and the release tarballs for
/// `finalclues update` (the contracts' download host, `https://dl.<domain>`).
pub const DEFAULT_DOWNLOAD_URL: &str = "https://dl.finalclues.com";
/// Base URL of the FinalClues website (`<SITE_URL>` in the contracts), used for the
/// `/account/` page and for buying minutes. Override with `account.site_url`.
pub const DEFAULT_SITE_URL: &str = "https://finalclues.com";

/// The values in `[shortcuts]`: full key path, default accelerator, description.
///
/// The action names are the same as the legacy Electron `main/shortcuts.js`
/// table (ported to Tauri handling in `foxai-app`). The paths are stored in
/// full so [`key_spec`] can resolve them without a per-action match.
///
/// Defaults use `Ctrl+Alt` (Tauri's `Ctrl`, which is macos Control) for almost
/// every action: on macOS that is Control+Option, which types nothing, unlike
/// plain `Alt+<key>` (Option+letter produces characters such as `ç` or `µ`) and
/// unlike `CmdOrCtrl+Arrow` / `CmdOrCtrl+Shift+Z` / `CmdOrCtrl+,`, which are
/// text navigation, redo and settings in every other app. The only exceptions
/// are `toggle_overlay` and `quit`, which keep their established chords. In
/// `foxai-app`, only `toggle_overlay`, `toggle_voice` and `screenshot` are
/// registered while the overlay is hidden; the rest are overlay-scoped.
pub const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("shortcuts.screenshot", "Ctrl+Alt+S", "Take a screenshot"),
    (
        "shortcuts.screenshot_continue",
        "Ctrl+Alt+X",
        "Take a screenshot and continue the current thread",
    ),
    (
        "shortcuts.error_capture",
        "Ctrl+Alt+E",
        "Capture an error from the screen or clipboard",
    ),
    (
        "shortcuts.cycle_language",
        "Ctrl+Alt+L",
        "Switch to the next programming language",
    ),
    (
        "shortcuts.toggle_visibility",
        "Ctrl+Alt+V",
        "Show or hide the answer overlay",
    ),
    (
        "shortcuts.toggle_overlay",
        "CmdOrCtrl+Shift+Space",
        "Show or hide the answer overlay",
    ),
    (
        "shortcuts.clear_session",
        "Ctrl+Alt+Backspace",
        "Clear the current session memory",
    ),
    (
        "shortcuts.settings",
        "Ctrl+Alt+O",
        "Open the settings window",
    ),
    (
        "shortcuts.toggle_voice",
        "Ctrl+Alt+R",
        "Start or stop listening to the other side",
    ),
    (
        "shortcuts.dictation",
        "Ctrl+Alt+M",
        "Start and stop dictation",
    ),
    (
        "shortcuts.project_next",
        "Ctrl+Alt+Period",
        "Show the next project file",
    ),
    (
        "shortcuts.project_prev",
        "Ctrl+Alt+Comma",
        "Show the previous project file",
    ),
    (
        "shortcuts.project_parent",
        "Ctrl+Alt+Slash",
        "Show the parent of the current project file",
    ),
    (
        "shortcuts.project_toggle_mode",
        "Ctrl+Alt+F",
        "Toggle between the project and single-file views",
    ),
    (
        "shortcuts.version_prev",
        "Ctrl+Alt+BracketLeft",
        "Show the previous version of this code",
    ),
    (
        "shortcuts.version_next",
        "Ctrl+Alt+BracketRight",
        "Show the next version of this code",
    ),
    (
        "shortcuts.item_prev",
        "Ctrl+Alt+J",
        "Show the previous file or snippet",
    ),
    (
        "shortcuts.item_next",
        "Ctrl+Alt+K",
        "Show the next file or snippet",
    ),
    (
        "shortcuts.undo",
        "Ctrl+Alt+Z",
        "Undo the last answer in the primary window",
    ),
    (
        "shortcuts.scroll_up",
        "Ctrl+Alt+Up",
        "Scroll the answer overlay up",
    ),
    (
        "shortcuts.scroll_down",
        "Ctrl+Alt+Down",
        "Scroll the answer overlay down",
    ),
    (
        "shortcuts.scroll_left",
        "Ctrl+Alt+Left",
        "Scroll the answer overlay left",
    ),
    (
        "shortcuts.scroll_right",
        "Ctrl+Alt+Right",
        "Scroll the answer overlay right",
    ),
    (
        "shortcuts.click_through",
        "Ctrl+Alt+I",
        "Let mouse clicks pass through the answer overlay",
    ),
    (
        "shortcuts.cycle_tabs",
        "Ctrl+Alt+T",
        "Select the next tab (Design, Code, Notes) in the answer overlay",
    ),
    (
        "shortcuts.toggle_mode",
        "Ctrl+Alt+A",
        "Switch the meeting between Notes (transcribing) and Assist (live answers)",
    ),
    (
        "shortcuts.confirm",
        "Ctrl+Alt+Enter",
        "Press the main button on the overlay card",
    ),
    (
        "shortcuts.dismiss",
        "Ctrl+Alt+Escape",
        "Close the overlay card or shortcut list",
    ),
    (
        "shortcuts.copy",
        "Ctrl+Alt+C",
        "Copy the code or the answer",
    ),
    (
        "shortcuts.permissions",
        "Ctrl+Alt+P",
        "Open the permission checklist",
    ),
    ("shortcuts.help", "Ctrl+Alt+H", "Show all shortcuts"),
    ("shortcuts.quit", "CmdOrCtrl+Alt+Q", "Quit FinalClues"),
];

/// The `[shortcuts]` action name (the path without its `shortcuts.` prefix).
pub fn shortcut_action(path: &str) -> &str {
    path.strip_prefix("shortcuts.").unwrap_or(path)
}

/// A configuration value type, used for `config get/set` type checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// TOML boolean.
    Bool,
    /// TOML integer.
    Int,
    /// TOML float.
    Float,
    /// TOML string.
    String,
    /// TOML array of strings.
    StringList,
}

impl ValueKind {
    /// Human-readable expectation for error messages.
    pub fn expected(self) -> &'static str {
        match self {
            Self::Bool => "a boolean (true or false)",
            Self::Int => "an integer",
            Self::Float => "a number",
            Self::String => "a string",
            Self::StringList => "a list of strings (comma separated or a JSON array)",
        }
    }
}

/// One settable configuration key.
#[derive(Debug, Clone, Copy)]
pub struct KeySpec {
    /// Dotted path, for example `voice.capture_mic`.
    pub path: &'static str,
    /// Type of the value.
    pub kind: ValueKind,
    /// One-line description shown by `finalclues config list` and docs.
    pub description: &'static str,
}

/// Every settable configuration key. Shortcut actions are added dynamically.
pub const KEYS: &[KeySpec] = &[
    KeySpec {
        path: "account.api_base_url",
        kind: ValueKind::String,
        description: "fox-api base URL",
    },
    KeySpec {
        path: "account.realtime_url",
        kind: ValueKind::String,
        description: "fox-realtime WebSocket URL",
    },
    KeySpec {
        path: "account.download_url",
        kind: ValueKind::String,
        description: "base URL serving releases/latest.json for `finalclues update`",
    },
    KeySpec {
        path: "account.site_url",
        kind: ValueKind::String,
        description: "website base URL for the account page and buying minutes",
    },
    KeySpec {
        path: "account.device_id",
        kind: ValueKind::String,
        description: "device id assigned by fox-api (set automatically)",
    },
    KeySpec {
        path: "account.email",
        kind: ValueKind::String,
        description: "email cached at login for `finalclues status`",
    },
    KeySpec {
        path: "meeting.folder_mode",
        kind: ValueKind::String,
        description: "default mode for Series meetings (`notes` or `assist`)",
    },
    KeySpec {
        path: "meeting.quick_mode",
        kind: ValueKind::String,
        description: "default mode for Quick meetings (`notes` or `assist`)",
    },
    KeySpec {
        path: "meeting.ask_on_listen",
        kind: ValueKind::Bool,
        description: "ask series or quick meeting before listening when no meeting is active",
    },
    KeySpec {
        path: "meeting.silence_prompt_minutes",
        kind: ValueKind::Int,
        description: "minutes of silence before offering to end the meeting (0 disables the prompt)",
    },
    KeySpec {
        path: "meeting.silence_end_minutes",
        kind: ValueKind::Int,
        description: "minutes of silence before ending the meeting automatically (0 never)",
    },
    KeySpec {
        path: "voice.capture_mic",
        kind: ValueKind::Bool,
        description: "capture the microphone in addition to system audio",
    },
    KeySpec {
        path: "voice.programming_language",
        kind: ValueKind::String,
        description: "preferred programming language for answers",
    },
    KeySpec {
        path: "voice.spoken_language",
        kind: ValueKind::String,
        description: "Language you speak in meetings (en, hi, es…; auto to detect)",
    },
    KeySpec {
        path: "voice.auto_screenshot",
        kind: ValueKind::Bool,
        description: "allow FinalClues to take screenshots when a question refers to the screen",
    },
    KeySpec {
        path: "voice.answer_style",
        kind: ValueKind::String,
        description: "How the suggested answer is shown: bullets (short points) or paragraph",
    },
    KeySpec {
        path: "voice.stt_keyterms",
        kind: ValueKind::StringList,
        description: "words to bias speech recognition towards",
    },
    KeySpec {
        path: "project.workspace_dir",
        kind: ValueKind::String,
        description: "project folder to share with FinalClues (empty disables project mode)",
    },
    KeySpec {
        path: "profile.resume_path",
        kind: ValueKind::String,
        description: "résumé file to attach",
    },
    KeySpec {
        path: "profile.profile_path",
        kind: ValueKind::String,
        description: "profile file to attach",
    },
    KeySpec {
        path: "ui.opacity",
        kind: ValueKind::Float,
        description: "answer overlay opacity, between 0.0 and 1.0",
    },
    KeySpec {
        path: "ui.click_through",
        kind: ValueKind::Bool,
        description: "let mouse clicks pass through the overlay (default true, matching the legacy overlay)",
    },
    KeySpec {
        path: "ui.detect_calls",
        kind: ValueKind::Bool,
        description: "offer to start a meeting when a call is detected (never records automatically)",
    },
    KeySpec {
        path: "ui.suggest_folders",
        kind: ValueKind::Bool,
        description: "suggest the series last used for a detected meeting app",
    },
    KeySpec {
        path: "ui.theme",
        kind: ValueKind::String,
        description: "colour theme: `light` (default), `dark` or `system`",
    },
    KeySpec {
        path: "notice.accepted_version",
        kind: ValueKind::Int,
        description: "privacy and usage notice version the user accepted",
    },
    KeySpec {
        path: "memory.acknowledged",
        kind: ValueKind::Bool,
        description: "the user accepted that series meetings are stored in their account",
    },
    KeySpec {
        path: "coach.enabled",
        kind: ValueKind::Bool,
        description: "observe the connected project and screen for proactive code-coach notes",
    },
    KeySpec {
        path: "coach.excluded_apps",
        kind: ValueKind::StringList,
        description: "window owner names that are never captured automatically (e.g. 1Password)",
    },
    KeySpec {
        path: "telemetry.crash_reports",
        kind: ValueKind::Bool,
        description: "send anonymous crash reports (never meeting content)",
    },
    KeySpec {
        path: "telemetry.usage_analytics",
        kind: ValueKind::Bool,
        description: "send anonymous usage analytics (counts and timings only)",
    },
];

/// Keys for every shortcut action: `shortcuts.<action>`.
pub fn shortcut_specs() -> impl Iterator<Item = KeySpec> {
    SHORTCUTS.iter().map(|(path, _, description)| KeySpec {
        path,
        kind: ValueKind::String,
        description,
    })
}

fn shortcut_defaults() -> BTreeMap<String, String> {
    SHORTCUTS
        .iter()
        .map(|(path, accelerator, _)| (shortcut_action(path).to_owned(), (*accelerator).to_owned()))
        .collect()
}

/// `[account]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountConfig {
    /// Base URL of fox-api, including scheme and no trailing slash.
    pub api_base_url: String,
    /// WebSocket URL of fox-realtime.
    pub realtime_url: String,
    /// Base URL serving the release manifest and tarballs for `finalclues update`.
    pub download_url: String,
    /// Base URL of the FinalClues website (`<SITE_URL>`), used for the account
    /// page and buying minutes.
    pub site_url: String,
    /// Device id assigned by fox-api at login. Not a secret.
    pub device_id: String,
    /// Last email returned by fox-api, used by `finalclues status`.
    pub email: String,
}

impl Default for AccountConfig {
    fn default() -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE_URL.to_owned(),
            realtime_url: DEFAULT_REALTIME_URL.to_owned(),
            download_url: DEFAULT_DOWNLOAD_URL.to_owned(),
            site_url: DEFAULT_SITE_URL.to_owned(),
            device_id: String::new(),
            email: String::new(),
        }
    }
}

/// `[meeting]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeetingConfig {
    /// Default mode for Series meetings: `"notes"` or `"assist"`.
    pub folder_mode: String,
    /// Default mode for Quick meetings: `"notes"` or `"assist"`.
    pub quick_mode: String,
    /// Ask "series or a quick meeting" before listening when no meeting is
    /// active. `false` restores the immediate quick meeting.
    pub ask_on_listen: bool,
    /// Minutes of silence in an active meeting before offering to end it
    /// (`0` disables the prompt).
    pub silence_prompt_minutes: i64,
    /// Minutes of silence in an active meeting before ending it automatically
    /// (`0` never ends it).
    pub silence_end_minutes: i64,
}

impl Default for MeetingConfig {
    fn default() -> Self {
        Self {
            folder_mode: "assist".to_owned(),
            quick_mode: "assist".to_owned(),
            ask_on_listen: true,
            silence_prompt_minutes: 3,
            silence_end_minutes: 10,
        }
    }
}

/// `[voice]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    /// Capture the microphone as well as system audio.
    pub capture_mic: bool,
    /// Preferred programming language for answers.
    pub programming_language: String,
    /// Language the user speaks in meetings (ISO-639-1, or `"auto"` to let the
    /// server detect it).
    pub spoken_language: String,
    /// Allow FinalClues to take screenshots when the other side refers to the screen.
    pub auto_screenshot: bool,
    /// How the suggested answer is shown: `"bullets"` (short points) or
    /// `"paragraph"`.
    pub answer_style: String,
    /// Terms passed to the speech-to-text provider to improve recognition.
    pub stt_keyterms: Vec<String>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            capture_mic: true,
            programming_language: "python".to_owned(),
            spoken_language: "en".to_owned(),
            auto_screenshot: true,
            answer_style: "bullets".to_owned(),
            stt_keyterms: Vec::new(),
        }
    }
}

/// `[project]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectConfig {
    /// Folder scanned as the project workspace; empty disables project mode.
    pub workspace_dir: String,
}

/// `[profile]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProfileConfig {
    /// Résumé file path; empty means none.
    pub resume_path: String,
    /// Profile file path; empty means none.
    pub profile_path: String,
}

/// `[ui]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Answer overlay opacity, between 0.0 and 1.0.
    pub opacity: f64,
    /// Let mouse clicks pass through the overlay. Defaults to `true`, which
    /// matches the legacy overlay (it always ignored mouse events); set to
    /// `false` to make the overlay interactive.
    pub click_through: bool,
    /// Offer to start a meeting when a call is detected (macOS). The app never
    /// starts recording on its own.
    pub detect_calls: bool,
    /// Suggest the series last used for the detected meeting app.
    pub suggest_folders: bool,
    /// Colour theme: `light` (the default), `dark` or `system`.
    pub theme: String,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            opacity: 0.95,
            // The legacy overlay always ignored mouse events; the user can
            // override it through this key.
            click_through: false,
            detect_calls: true,
            suggest_folders: true,
            // Light is the default; the site and the app both start light.
            theme: "light".to_owned(),
        }
    }
}

/// `[notice]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NoticeConfig {
    /// Privacy and usage notice version accepted by the user; 0 means none.
    pub accepted_version: i64,
}

/// `[memory]` settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MemoryConfig {
    /// True after the user explicitly accepted the cloud-memory first-run
    /// notice. Series meetings wait for this acknowledgement.
    pub acknowledged: bool,
}

/// `[telemetry]` settings (C11). Both switches default to on; the environment
/// (`DO_NOT_TRACK`, `FOXAI_NO_TELEMETRY`) or a missing build-time key can still
/// turn telemetry off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    /// Send anonymous crash reports to Sentry. Never includes meeting content.
    pub crash_reports: bool,
    /// Send anonymous usage analytics to PostHog (counts and timings only).
    pub usage_analytics: bool,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            crash_reports: true,
            usage_analytics: true,
        }
    }
}

/// `[coach]` settings (C14).
///
/// The code coach is on by default. `excluded_apps` lists window owner names
/// (compared case-insensitively, substring match) whose screen is never
/// captured automatically; `voice.auto_screenshot` remains the master pause
/// switch for every automatic capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoachConfig {
    /// Observe the project and screen for proactive coaching.
    pub enabled: bool,
    /// Window owner names that are never captured automatically.
    pub excluded_apps: Vec<String>,
}

impl Default for CoachConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            excluded_apps: Vec::new(),
        }
    }
}

/// The complete typed configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `[account]`
    pub account: AccountConfig,
    /// `[meeting]`
    pub meeting: MeetingConfig,
    /// `[voice]`
    pub voice: VoiceConfig,
    /// `[project]`
    pub project: ProjectConfig,
    /// `[profile]`
    pub profile: ProfileConfig,
    /// `[shortcuts]`, action name to accelerator string.
    pub shortcuts: BTreeMap<String, String>,
    /// `[ui]`
    pub ui: UiConfig,
    /// `[notice]`
    pub notice: NoticeConfig,
    /// `[memory]`
    pub memory: MemoryConfig,
    /// `[coach]`
    pub coach: CoachConfig,
    /// `[telemetry]`
    pub telemetry: TelemetryConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            account: AccountConfig::default(),
            meeting: MeetingConfig::default(),
            voice: VoiceConfig::default(),
            project: ProjectConfig::default(),
            profile: ProfileConfig::default(),
            shortcuts: shortcut_defaults(),
            ui: UiConfig::default(),
            notice: NoticeConfig::default(),
            memory: MemoryConfig::default(),
            coach: CoachConfig::default(),
            telemetry: TelemetryConfig::default(),
        }
    }
}

/// The website account page URL (`<site_url>/account/`), or `None` when no
/// site URL is configured. Buying minutes happens on that page.
pub fn account_url(site_url: &str) -> Option<String> {
    let base = site_url.trim().trim_end_matches('/');
    if base.is_empty() {
        None
    } else {
        Some(format!("{base}/account/"))
    }
}

/// Errors from reading, validating or writing the configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("failed to read {path}: {source}")]
    Read {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file could not be written.
    #[error("failed to write {path}: {source}")]
    Write {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not valid TOML or has the wrong types.
    #[error("invalid configuration in {path}: {message}")]
    Parse {
        /// Path that failed.
        path: PathBuf,
        /// Parser or deserializer message.
        message: String,
    },
    /// A key outside the schema was requested.
    #[error("unknown config key `{key}`. Valid keys are: {valid}")]
    UnknownKey {
        /// The attempted key.
        key: String,
        /// Comma-separated list of valid keys.
        valid: String,
    },
    /// The value cannot be stored in the key.
    #[error("invalid value for `{key}`: expected {expected}, got `{value}`")]
    InvalidValue {
        /// The key being set.
        key: String,
        /// Expected type description.
        expected: &'static str,
        /// The raw value.
        value: String,
    },
    /// Serializing the typed configuration failed.
    #[error("failed to serialize configuration: {0}")]
    Serialize(String),
}

/// Return the schema entry for a key, including shortcut actions.
pub fn key_spec(key: &str) -> Option<KeySpec> {
    if key.starts_with("shortcuts.") {
        return SHORTCUTS
            .iter()
            .find(|(path, _, _)| *path == key)
            .map(|(path, _, description)| KeySpec {
                path,
                kind: ValueKind::String,
                description,
            });
    }
    KEYS.iter().copied().find(|spec| spec.path == key)
}

/// Every key accepted by `finalclues config set`, sorted.
pub fn valid_keys() -> Vec<String> {
    let mut keys: Vec<String> = KEYS.iter().map(|spec| spec.path.to_owned()).collect();
    keys.extend(shortcut_specs().map(|spec| spec.path.to_owned()));
    keys
}

fn parse_bool(key: &str, raw: &str) -> Result<bool, ConfigError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        _ => Err(ConfigError::InvalidValue {
            key: key.to_owned(),
            expected: ValueKind::Bool.expected(),
            value: raw.to_owned(),
        }),
    }
}

fn parse_int(key: &str, raw: &str) -> Result<i64, ConfigError> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| ConfigError::InvalidValue {
            key: key.to_owned(),
            expected: ValueKind::Int.expected(),
            value: raw.to_owned(),
        })
}

fn parse_float(key: &str, raw: &str) -> Result<f64, ConfigError> {
    raw.trim()
        .parse::<f64>()
        .map_err(|_| ConfigError::InvalidValue {
            key: key.to_owned(),
            expected: ValueKind::Float.expected(),
            value: raw.to_owned(),
        })
}

fn parse_string_list(key: &str, raw: &str) -> Result<Vec<String>, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        let value: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|_| ConfigError::InvalidValue {
                key: key.to_owned(),
                expected: ValueKind::StringList.expected(),
                value: raw.to_owned(),
            })?;
        let array = value.as_array().ok_or_else(|| ConfigError::InvalidValue {
            key: key.to_owned(),
            expected: ValueKind::StringList.expected(),
            value: raw.to_owned(),
        })?;
        let mut items = Vec::with_capacity(array.len());
        for item in array {
            match item.as_str() {
                Some(text) => items.push(text.to_owned()),
                None => {
                    return Err(ConfigError::InvalidValue {
                        key: key.to_owned(),
                        expected: ValueKind::StringList.expected(),
                        value: raw.to_owned(),
                    });
                }
            }
        }
        Ok(items)
    } else if trimmed.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(trimmed
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect())
    }
}

fn validate_value(key: &str, kind: ValueKind, raw: &str) -> Result<Value, ConfigError> {
    match kind {
        ValueKind::Bool => Ok(Value::from(parse_bool(key, raw)?)),
        ValueKind::Int => {
            let number = parse_int(key, raw)?;
            if key.starts_with("meeting.silence_") && number < 0 {
                return Err(ConfigError::InvalidValue {
                    key: key.to_owned(),
                    expected: "a whole number of minutes, 0 or more",
                    value: raw.to_owned(),
                });
            }
            Ok(Value::from(number))
        }
        ValueKind::Float => {
            let number = parse_float(key, raw)?;
            if key == "ui.opacity" && !(0.0..=1.0).contains(&number) {
                return Err(ConfigError::InvalidValue {
                    key: key.to_owned(),
                    expected: "a number between 0.0 and 1.0",
                    value: raw.to_owned(),
                });
            }
            Ok(Value::from(number))
        }
        ValueKind::String => {
            // The two meeting-mode keys are enums; accepting anything else
            // would silently fall back to a default the user did not choose.
            if key.starts_with("meeting.") && key.ends_with("_mode") {
                let mode = raw.trim().to_ascii_lowercase();
                if mode != "notes" && mode != "assist" {
                    return Err(ConfigError::InvalidValue {
                        key: key.to_owned(),
                        expected: "`notes` or `assist`",
                        value: raw.to_owned(),
                    });
                }
                return Ok(Value::from(mode));
            }
            // The answer style is an enum (`bullets` or `paragraph`); anything
            // else would silently fall back to a shape the user did not choose.
            if key == "voice.answer_style" {
                let style = raw.trim().to_ascii_lowercase();
                if style != "bullets" && style != "paragraph" {
                    return Err(ConfigError::InvalidValue {
                        key: key.to_owned(),
                        expected: "`bullets` or `paragraph`",
                        value: raw.to_owned(),
                    });
                }
                return Ok(Value::from(style));
            }
            // The theme is an enum too; anything else would silently fall back
            // to a default the user did not pick.
            if key == "ui.theme" {
                let theme = raw.trim().to_ascii_lowercase();
                if theme != "light" && theme != "dark" && theme != "system" {
                    return Err(ConfigError::InvalidValue {
                        key: key.to_owned(),
                        expected: "`light`, `dark` or `system`",
                        value: raw.to_owned(),
                    });
                }
                return Ok(Value::from(theme));
            }
            Ok(Value::from(raw.to_owned()))
        }
        ValueKind::StringList => {
            let list = parse_string_list(key, raw)?;
            Ok(Value::from(toml_edit::Array::from_iter(
                list.into_iter().map(Value::from),
            )))
        }
    }
}

fn set_in_table(table: &mut Table, parts: &[&str], value: Value) {
    let Some((first, rest)) = parts.split_first() else {
        return;
    };

    if rest.is_empty() {
        table.insert(first, Item::Value(value));
        return;
    }

    let item = table
        .entry(first)
        .or_insert_with(|| Item::Table(Table::new()));

    if item.is_inline_table() {
        let previous = std::mem::replace(item, Item::Table(Table::new()));
        if let Item::Value(Value::InlineTable(inline)) = previous
            && let Item::Table(converted) = item
        {
            for (key, inner) in inline {
                converted.insert(&key, Item::Value(inner));
            }
        }
    } else if !item.is_table() {
        *item = Item::Table(Table::new());
    }

    if let Item::Table(inner) = item {
        set_in_table(inner, rest, value);
    }
}

fn merge(base: &mut toml::Value, overlay: toml::Value) {
    match (base, overlay) {
        (toml::Value::Table(base), toml::Value::Table(overlay)) => {
            for (key, value) in overlay {
                if let Some(existing) = base.get_mut(&key) {
                    merge(existing, value);
                } else {
                    base.insert(key, value);
                }
            }
        }
        (base, overlay) => *base = overlay,
    }
}

fn flatten(prefix: &str, value: &toml::Value, out: &mut Vec<(String, String)>) {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, child, out);
            }
        }
        value => out.push((prefix.to_owned(), format_value(value))),
    }
}

fn format_value(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => text.clone(),
        toml::Value::Integer(number) => number.to_string(),
        toml::Value::Float(number) => number.to_string(),
        toml::Value::Boolean(flag) => flag.to_string(),
        toml::Value::Array(items) => items
            .iter()
            .map(format_value)
            .collect::<Vec<_>>()
            .join(", "),
        toml::Value::Datetime(datetime) => datetime.to_string(),
        toml::Value::Table(_) => String::new(),
    }
}

/// The default file written when no configuration exists yet. Keeping this as
/// text (instead of serializing [`Config`]) gives new files useful comments.
const DEFAULT_CONFIG: &str = r#"# FinalClues configuration.
# The refresh token is stored in a user-only credentials file, never in this file.
# `finalclues config set <key> <value>` edits this file without losing comments.

[account]
# Base URL of fox-api.
api_base_url = "https://api.finalclues.com"
# WebSocket URL of fox-realtime.
realtime_url = "wss://rt.finalclues.com/ws"
# Base URL serving releases/latest.json and the tarballs for `finalclues update`.
download_url = "https://dl.finalclues.com"
# Website base URL (the account page and `finalclues buy`).
site_url = "https://finalclues.com"
# Set automatically by `finalclues login`.
device_id = ""
# Set automatically by `finalclues login`; shown by `finalclues status`.
email = ""

[meeting]
# Default mode for Series meetings: "assist" answers live, "notes" transcribes only.
folder_mode = "assist"
# Default mode for Quick meetings; switch mid-meeting with the toggle_mode shortcut.
quick_mode = "assist"
# Ask "series or a quick meeting" before listening when no meeting is active.
ask_on_listen = true
# Ask to end the meeting after this many silent minutes (0 disables the prompt).
silence_prompt_minutes = 3
# End the meeting automatically after this many silent minutes (0 never ends it).
silence_end_minutes = 10

[voice]
# Capture the microphone as well as system audio.
capture_mic = true
# Preferred programming language for answers.
programming_language = "python"
# Language you speak in meetings; "auto" lets the server detect it.
spoken_language = "en"
# Allow screenshots when the other side refers to the screen.
auto_screenshot = true
# How the suggested answer is shown: "bullets" (short points) or "paragraph".
answer_style = "bullets"
# Words to bias speech recognition towards. Example: ["Kubernetes", "Tauri"]
stt_keyterms = []

[project]
# Folder shared as the project workspace. Empty disables project mode.
workspace_dir = ""

[profile]
# Optional résumé and profile files.
resume_path = ""
profile_path = ""

[shortcuts]
# Accelerators use the same names as the desktop app: CmdOrCtrl, Ctrl, Alt, Shift.
# Defaults use Ctrl+Alt (Control+Option on macOS, which types nothing) so they
# do not collide with normal typing in other apps. Only toggle_overlay,
# toggle_voice and screenshot stay registered while the overlay is hidden.
screenshot = "Ctrl+Alt+S"
screenshot_continue = "Ctrl+Alt+X"
error_capture = "Ctrl+Alt+E"
cycle_language = "Ctrl+Alt+L"
toggle_visibility = "Ctrl+Alt+V"
toggle_overlay = "CmdOrCtrl+Shift+Space"
clear_session = "Ctrl+Alt+Backspace"
settings = "Ctrl+Alt+O"
toggle_voice = "Ctrl+Alt+R"
dictation = "Ctrl+Alt+M"
project_next = "Ctrl+Alt+Period"
project_prev = "Ctrl+Alt+Comma"
project_parent = "Ctrl+Alt+Slash"
project_toggle_mode = "Ctrl+Alt+F"
version_prev = "Ctrl+Alt+BracketLeft"
version_next = "Ctrl+Alt+BracketRight"
item_prev = "Ctrl+Alt+J"
item_next = "Ctrl+Alt+K"
undo = "Ctrl+Alt+Z"
scroll_up = "Ctrl+Alt+Up"
scroll_down = "Ctrl+Alt+Down"
scroll_left = "Ctrl+Alt+Left"
scroll_right = "Ctrl+Alt+Right"
click_through = "Ctrl+Alt+I"
cycle_tabs = "Ctrl+Alt+T"
toggle_mode = "Ctrl+Alt+A"
confirm = "Ctrl+Alt+Enter"
dismiss = "Ctrl+Alt+Escape"
copy = "Ctrl+Alt+C"
permissions = "Ctrl+Alt+P"
help = "Ctrl+Alt+H"
quit = "CmdOrCtrl+Alt+Q"

[ui]
# Answer overlay opacity, between 0.0 and 1.0.
opacity = 0.95
# Stealth mode: mouse clicks pass through the overlay; use the shortcuts.
click_through = false
# Offer to start a meeting when a call is detected (never records automatically).
detect_calls = true
# Suggest the series last used for a detected meeting app.
suggest_folders = true
# Colour theme: "light" (default), "dark" or "system".
theme = "light"

[notice]
# Privacy and usage notice version accepted by the user; 0 means none.
accepted_version = 0

[memory]
# Set once the user accepted the first-run cloud-memory notice.
acknowledged = false

[telemetry]
# Send anonymous crash reports to Sentry (never meeting content).
crash_reports = true
# Send anonymous usage analytics to PostHog (counts and timings only).
usage_analytics = true
"#;

/// A configuration file backed by a format-preserving TOML document.
#[derive(Debug, Clone)]
pub struct ConfigFile {
    path: PathBuf,
    doc: DocumentMut,
}

impl ConfigFile {
    /// Load `path`, using the commented default document when it is missing.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, ConfigError> {
        let path = path.into();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
            Err(source) => return Err(ConfigError::Read { path, source }),
        };
        Self::from_text(path, &text)
    }

    /// Parse a configuration from text. `path` is only used in errors.
    pub fn from_text(path: impl Into<PathBuf>, text: &str) -> Result<Self, ConfigError> {
        let path = path.into();
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|err| ConfigError::Parse {
                path: path.clone(),
                message: err.to_string(),
            })?;
        let file = Self { path, doc };
        file.config()?;
        Ok(file)
    }

    /// Path of the file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The typed configuration, with defaults for missing keys and shortcut
    /// actions.
    pub fn config(&self) -> Result<Config, ConfigError> {
        let mut config: Config =
            toml::from_str(&self.doc.to_string()).map_err(|err| ConfigError::Parse {
                path: self.path.clone(),
                message: err.to_string(),
            })?;
        for (action, accelerator) in shortcut_defaults() {
            config.shortcuts.entry(action).or_insert(accelerator);
        }
        Ok(config)
    }

    /// Get a single value as display text.
    pub fn get(&self, key: &str) -> Result<String, ConfigError> {
        let spec = key_spec(key).ok_or_else(|| ConfigError::UnknownKey {
            key: key.to_owned(),
            valid: valid_keys().join(", "),
        })?;
        let config = self.config()?;
        let value = toml::Value::try_from(&config)
            .map_err(|err| ConfigError::Serialize(err.to_string()))?;
        let mut current = &value;
        for part in spec.path.split('.') {
            current = current
                .get(part)
                .ok_or_else(|| ConfigError::Serialize(format!("missing key `{key}`")))?;
        }
        Ok(format_value(current))
    }

    /// Set a single value, validating it against the schema.
    pub fn set(&mut self, key: &str, raw: &str) -> Result<(), ConfigError> {
        let spec = key_spec(key).ok_or_else(|| ConfigError::UnknownKey {
            key: key.to_owned(),
            valid: valid_keys().join(", "),
        })?;
        let value = validate_value(key, spec.kind, raw)?;

        let mut candidate = self.doc.clone();
        let parts: Vec<&str> = spec.path.split('.').collect();
        set_in_table(candidate.as_table_mut(), &parts, value);

        // Validate the whole document before committing, so a bad edit never
        // leaves the in-memory document half changed.
        let check = Self {
            path: self.path.clone(),
            doc: candidate.clone(),
        };
        check.config()?;

        self.doc = candidate;
        Ok(())
    }

    /// Set a value directly from a raw TOML value, used for values that were
    /// already validated by the caller.
    pub fn set_bool(&mut self, key: &str, value: bool) -> Result<(), ConfigError> {
        self.set(key, if value { "true" } else { "false" })
    }

    /// Set an integer value.
    pub fn set_int(&mut self, key: &str, value: i64) -> Result<(), ConfigError> {
        self.set(key, &value.to_string())
    }

    /// Set a string value.
    pub fn set_string(&mut self, key: &str, value: &str) -> Result<(), ConfigError> {
        self.set(key, value)
    }

    /// All keys and values, including unknown keys preserved from the file.
    pub fn entries(&self) -> Result<Vec<(String, String)>, ConfigError> {
        let config = self.config()?;
        let mut merged = toml::Value::try_from(&config)
            .map_err(|err| ConfigError::Serialize(err.to_string()))?;
        let document: toml::Value =
            toml::from_str(&self.doc.to_string()).map_err(|err| ConfigError::Parse {
                path: self.path.clone(),
                message: err.to_string(),
            })?;
        merge(&mut merged, document);

        let mut entries = Vec::new();
        flatten("", &merged, &mut entries);
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(entries)
    }

    /// Write the document back to disk, creating the parent directory.
    pub fn save(&self) -> Result<(), ConfigError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                path: self.path.clone(),
                source,
            })?;
        }
        fs::write(&self.path, self.doc.to_string()).map_err(|source| ConfigError::Write {
            path: self.path.clone(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_typed_defaults() {
        let file = ConfigFile::from_text("config.toml", "").expect("empty config parses");
        assert_eq!(file.config().expect("defaults"), Config::default());
    }

    #[test]
    fn existing_files_get_new_shortcut_defaults() {
        // A config written before the item/version shortcuts existed has no
        // such keys; loading it fills them in from the defaults table.
        let old = "[shortcuts]\ncopy = \"Ctrl+Alt+C\"\n";
        let file = ConfigFile::from_text("config.toml", old).expect("parse");
        let config = file.config().expect("defaults");
        assert_eq!(
            config.shortcuts.get("version_prev").map(String::as_str),
            Some("Ctrl+Alt+BracketLeft")
        );
        assert_eq!(
            config.shortcuts.get("version_next").map(String::as_str),
            Some("Ctrl+Alt+BracketRight")
        );
        assert_eq!(
            config.shortcuts.get("item_prev").map(String::as_str),
            Some("Ctrl+Alt+J")
        );
        assert_eq!(
            config.shortcuts.get("item_next").map(String::as_str),
            Some("Ctrl+Alt+K")
        );
        // An explicit value still wins.
        assert_eq!(file.get("shortcuts.copy").expect("get"), "Ctrl+Alt+C");
    }

    #[test]
    fn template_contains_every_key() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert_eq!(config, Config::default());
        for key in valid_keys() {
            assert!(
                file.get(&key).is_ok(),
                "template should contain a value for {key}"
            );
        }
    }

    #[test]
    fn setting_unknown_key_lists_valid_keys() {
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        let error = file.set("voice.nope", "1").expect_err("must fail");
        let message = error.to_string();
        assert!(message.contains("unknown config key `voice.nope`"));
        assert!(message.contains("voice.capture_mic"));
        assert!(message.contains("shortcuts.dictation"));
    }

    #[test]
    fn the_overlay_is_clickable_by_default() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        // The legacy overlay ignored mouse events (click-through); the config
        // default keeps that so it is only ever a user override.
        assert!(!config.ui.click_through);
        assert!(config.ui.suggest_folders, "folder suggestions default on");
        assert_eq!(
            file.get("shortcuts.click_through").expect("get"),
            "Ctrl+Alt+I"
        );
    }

    #[test]
    fn list_values_round_trip() {
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("voice.stt_keyterms", "Tauri, Rust").expect("set");
        assert_eq!(file.get("voice.stt_keyterms").expect("get"), "Tauri, Rust");
        file.set("voice.stt_keyterms", "[\"a\",\"b\"]")
            .expect("set");
        assert_eq!(file.get("voice.stt_keyterms").expect("get"), "a, b");
    }

    #[test]
    fn opacity_is_range_checked() {
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        assert!(file.set("ui.opacity", "1.5").is_err());
        assert!(file.set("ui.opacity", "0.5").is_ok());
        assert_eq!(file.get("ui.opacity").expect("get"), "0.5");
    }

    #[test]
    fn type_errors_name_the_expected_type() {
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        let error = file
            .set("voice.capture_mic", "maybe")
            .expect_err("must fail");
        assert!(error.to_string().contains("a boolean"));
        let error = file
            .set("notice.accepted_version", "one")
            .expect_err("must fail");
        assert!(error.to_string().contains("an integer"));
    }

    #[test]
    fn meeting_mode_defaults_are_assist_for_folders_and_quick() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert_eq!(config.meeting.folder_mode, "assist");
        assert_eq!(config.meeting.quick_mode, "assist");
        assert_eq!(file.get("meeting.folder_mode").expect("get"), "assist");
        assert_eq!(file.get("meeting.quick_mode").expect("get"), "assist");

        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("meeting.quick_mode", "Notes").expect("case folds");
        assert_eq!(file.get("meeting.quick_mode").expect("get"), "notes");
        assert!(file.set("meeting.quick_mode", "always").is_err());
    }

    #[test]
    fn spoken_language_defaults_to_english_and_is_free_form() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert_eq!(config.voice.spoken_language, "en");
        assert_eq!(file.get("voice.spoken_language").expect("get"), "en");

        // An ISO code or `auto` are both plain strings.
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("voice.spoken_language", "hi").expect("set");
        assert_eq!(file.get("voice.spoken_language").expect("get"), "hi");
        file.set("voice.spoken_language", "auto").expect("set");
        assert_eq!(file.get("voice.spoken_language").expect("get"), "auto");
    }

    #[test]
    fn silence_thresholds_default_and_reject_negatives() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert_eq!(config.meeting.silence_prompt_minutes, 3);
        assert_eq!(config.meeting.silence_end_minutes, 10);
        assert_eq!(
            file.get("meeting.silence_prompt_minutes").expect("get"),
            "3"
        );
        assert_eq!(file.get("meeting.silence_end_minutes").expect("get"), "10");

        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("meeting.silence_prompt_minutes", "0")
            .expect("off");
        assert_eq!(
            file.get("meeting.silence_prompt_minutes").expect("get"),
            "0"
        );
        file.set("meeting.silence_end_minutes", "0").expect("never");
        assert_eq!(file.get("meeting.silence_end_minutes").expect("get"), "0");
        assert!(file.set("meeting.silence_prompt_minutes", "-1").is_err());
        assert!(file.set("meeting.silence_end_minutes", "-5").is_err());
    }

    #[test]
    fn listening_asks_before_starting_a_meeting_by_default() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert!(config.meeting.ask_on_listen);
        assert_eq!(file.get("meeting.ask_on_listen").expect("get"), "true");

        // The key is a boolean: anything else is rejected.
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("meeting.ask_on_listen", "false").expect("set");
        assert_eq!(file.get("meeting.ask_on_listen").expect("get"), "false");
        assert!(file.set("meeting.ask_on_listen", "sometimes").is_err());
    }

    #[test]
    fn theme_accepts_only_light_dark_or_system() {
        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("ui.theme", "Dark").expect("case folds");
        assert_eq!(file.get("ui.theme").expect("get"), "dark");
        file.set("ui.theme", "system").expect("system is valid");
        assert_eq!(file.get("ui.theme").expect("get"), "system");
        let error = file.set("ui.theme", "sepia").expect_err("must fail");
        assert!(error.to_string().contains("`light`, `dark` or `system`"));
        // The default config template ships light.
        let default =
            ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        assert_eq!(default.get("ui.theme").expect("get"), "light");
    }

    #[test]
    fn answer_style_defaults_to_bullets_and_accepts_only_two_values() {
        let file = ConfigFile::from_text("config.toml", DEFAULT_CONFIG).expect("template parses");
        let config = file.config().expect("defaults");
        assert_eq!(config.voice.answer_style, "bullets");
        assert_eq!(file.get("voice.answer_style").expect("get"), "bullets");

        let mut file = ConfigFile::from_text("config.toml", "").expect("parse");
        file.set("voice.answer_style", "Paragraph")
            .expect("case folds");
        assert_eq!(file.get("voice.answer_style").expect("get"), "paragraph");
        file.set("voice.answer_style", "bullets")
            .expect("bullets is valid");
        assert_eq!(file.get("voice.answer_style").expect("get"), "bullets");
        let error = file
            .set("voice.answer_style", "prose")
            .expect_err("must fail");
        assert!(error.to_string().contains("`bullets` or `paragraph`"));
    }

    #[test]
    fn every_default_shortcut_has_a_unique_accelerator() {
        let mut seen = std::collections::BTreeSet::new();
        for (path, accelerator, _) in SHORTCUTS {
            assert!(
                seen.insert(*accelerator),
                "{path} reuses the accelerator {accelerator}"
            );
        }
        assert_eq!(
            shortcut_defaults().get("toggle_mode").map(String::as_str),
            Some("Ctrl+Alt+A")
        );
    }

    #[test]
    fn default_shortcuts_avoid_text_editing_and_option_typing() {
        for (path, accelerator, _) in SHORTCUTS {
            let lower = accelerator.to_ascii_lowercase();
            let tokens: Vec<&str> = lower.split('+').collect();
            let (modifiers, key) = tokens.split_at(tokens.len() - 1);
            let key = key[0];
            let has = |name: &str| modifiers.contains(&name);
            let command = has("cmdorctrl") || has("cmd") || has("command");

            // A plain Alt+<key> (Option+letter/punctuation on macOS) types a
            // character such as `ç` or `µ`, so it must never be a default.
            let plain_option = has("alt") && !has("ctrl") && !has("control") && !command;
            assert!(
                !plain_option,
                "{path} uses a plain Alt+ chord that types a character on macOS: {accelerator}"
            );

            // CmdOrCtrl+arrow is text navigation in every app.
            assert!(
                !(command
                    && matches!(
                        key,
                        "up" | "down"
                            | "left"
                            | "right"
                            | "arrowup"
                            | "arrowdown"
                            | "arrowleft"
                            | "arrowright"
                    )),
                "{path} steals CmdOrCtrl+arrow text navigation: {accelerator}"
            );
            // CmdOrCtrl+Shift+Z is redo in every app.
            assert!(
                !(command && has("shift") && key == "z"),
                "{path} steals CmdOrCtrl+Shift+Z redo: {accelerator}"
            );
            // CmdOrCtrl+, opens the frontmost app's settings.
            assert!(
                !(command && matches!(key, "," | "comma")),
                "{path} steals CmdOrCtrl+, settings: {accelerator}"
            );
        }
    }

    #[test]
    fn account_url_is_none_without_a_site_url_and_joins_cleanly() {
        assert_eq!(account_url(""), None);
        assert_eq!(account_url("   "), None);
        assert_eq!(
            account_url("https://fox.example"),
            Some("https://fox.example/account/".to_owned())
        );
        assert_eq!(
            account_url("https://fox.example/"),
            Some("https://fox.example/account/".to_owned())
        );
    }

    #[test]
    fn site_url_defaults_to_the_production_site() {
        assert_eq!(Config::default().account.site_url, "https://finalclues.com");
        assert_eq!(
            account_url(DEFAULT_SITE_URL),
            Some("https://finalclues.com/account/".to_owned())
        );
    }
}
