//! The single overlay window's state: the status bar, the cards (edge states)
//! and the in-overlay sign-in.
//!
//! The overlay replaces the separate answer panel and diagram window, so the
//! state the page renders lives here: the page asks for it on load
//! (`overlay_state`) and then follows `overlay-state` events, which means an
//! event emitted while the page was still loading is never lost.
//!
//! Everything in this module is a pure function of frames and connection
//! events (plus a small mutexed store), so the mapping is unit tested without
//! a windowing system.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use foxai_capture::{AudioError, CaptureError};
use foxai_core::auth::AuthError;
use foxai_realtime::FatalReason;
use serde::Serialize;
use serde_json::Value;

use crate::frames::ServerFrame;
use crate::mapping::{MeetingMode, WorkspaceSource};
use crate::router::{WindowEmitter, WindowTarget};

/// The one-sentence message of the signed-out card (C8 §6).
pub const SIGNED_OUT_MESSAGE: &str = "Sign in to start a session.";
/// The terminal alternative shown under the signed-out card.
pub const SIGNED_OUT_HINT: &str =
    "Or run `fclues login` in a terminal — the app picks it up automatically.";
/// The one-sentence message of the privacy notice card (C5).
pub const NOTICE_MESSAGE: &str = "Accept the updated privacy notice in your browser to continue.";
/// The hint under the privacy notice card.
pub const NOTICE_HINT: &str = "FinalClues carries on by itself once you accept it.";
/// The one-sentence message of the first-run cloud-memory notice.
pub const MEMORY_NOTICE_MESSAGE: &str = "Series meetings are stored in your FinalClues account.";
/// What the first-run cloud-memory notice explains.
pub const MEMORY_NOTICE_HINT: &str = "Transcripts, answers and summaries from this series are saved to your account. You can export or delete them from the website at any time.";
/// Message of the idle hint.
pub const IDLE_WITHOUT_SHORTCUT: &str = "Run `fclues listen` to start listening.";

/// The state of the realtime connection, as shown in the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Connection {
    /// The first connection attempt has not finished yet.
    #[default]
    Connecting,
    /// `hello.ok` completed.
    Connected,
    /// The connection dropped; the client retries in place.
    Reconnecting,
    /// The server could not be reached at all.
    Offline,
}

/// Which card the overlay shows. The page picks the icon and the buttons from
/// the kind, so the wording stays in one place (here).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardKind {
    /// The checklist of macOS permissions.
    Permissions,
    /// No account is stored, or the device was signed out (C8 §4/§6).
    SignedOut,
    /// The privacy and usage notice must be accepted (C5).
    Notice,
    /// The first-run explanation that series meetings are stored in the cloud.
    MemoryNotice,
    /// The plan or the prepaid minutes are exhausted (C7).
    OutOfCredits,
    /// The connection dropped and is retrying.
    Reconnecting,
    /// The server could not be reached.
    Offline,
    /// Microphone (or system audio) access was denied.
    Microphone,
    /// Screen recording access was denied.
    ScreenRecording,
    /// The `finalclues-audio-tap` helper is missing.
    HelperMissing,
    /// Another device took over the account (`4409`).
    Replaced,
    /// The client is older than the server's minimum (`4426`).
    UpdateRequired,
    /// Any other failure that needs a retry.
    Problem,
    /// Connected, not listening, nothing on screen yet.
    Idle,
}

/// A card shown in the overlay: an icon, one sentence and (except for the idle
/// hint) a button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    /// Which edge state this is.
    pub kind: CardKind,
    /// One sentence explaining the state.
    pub message: String,
    /// Optional second line with the fix.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Card {
    fn new(kind: CardKind, message: impl Into<String>, hint: Option<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            hint,
        }
    }

    /// True for cards the user has to click (the overlay then takes the mouse).
    pub fn has_actions(&self) -> bool {
        self.kind != CardKind::Idle
    }
}

/// How far the in-overlay device login (C2) has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignInPhase {
    /// Asking fox-api for a device code.
    #[default]
    Starting,
    /// The code is shown; the user approves it in the browser.
    Waiting,
    /// The server asked us to poll more slowly.
    SlowDown,
    /// The user denied the login.
    Denied,
    /// The code expired before it was approved.
    Expired,
    /// The user cancelled.
    Cancelled,
    /// Any other failure.
    Error,
}

/// The in-overlay device login state (user code, page and progress).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInInfo {
    /// The code to type on the sign-in page.
    pub user_code: String,
    /// The page to open.
    pub verification_uri: String,
    /// The page with the code prefilled.
    pub verification_uri_complete: String,
    /// Where the flow is.
    pub phase: SignInPhase,
    /// Failure detail, when `phase` is `error`/`denied`/`expired`.
    pub error: String,
}

impl SignInInfo {
    /// A flow that just started but has no code yet.
    pub fn starting() -> Self {
        Self::default()
    }

    /// A flow whose code was issued.
    pub fn with_code(user_code: &str, verification_uri: &str, complete: &str) -> Self {
        Self {
            user_code: user_code.to_owned(),
            verification_uri: verification_uri.to_owned(),
            verification_uri_complete: complete.to_owned(),
            phase: SignInPhase::Waiting,
            error: String::new(),
        }
    }

    /// A flow that failed; the page offers a retry.
    pub fn failed(error: &AuthError) -> Self {
        let phase = match error {
            AuthError::LoginDenied => SignInPhase::Denied,
            AuthError::CodeExpired => SignInPhase::Expired,
            AuthError::Cancelled => SignInPhase::Cancelled,
            _ => SignInPhase::Error,
        };
        Self {
            phase,
            error: error.to_string(),
            ..Self::default()
        }
    }
}

/// The overlay routes/views. Only one is visible at a time, so panels never
/// stack over each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Route {
    /// The home start card (continue, a quick meeting, or a Series).
    #[default]
    Home,
    /// The live overlay content for the active (or a past) meeting.
    Meeting,
    /// Settings and the other configuration views.
    Settings,
}

impl Route {
    /// Parse the page's route names; unknown names fall back to home.
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "meeting" => Self::Meeting,
            "settings" => Self::Settings,
            _ => Self::Home,
        }
    }

    /// The name the page uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Meeting => "meeting",
            Self::Settings => "settings",
        }
    }
}

/// The meeting the overlay is showing, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingHeader {
    /// Stable id.
    pub id: String,
    /// Human title.
    pub title: String,
    /// Folder id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder_id: String,
    /// Folder name (the hidden auto folder's name for a quick meeting).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder_name: String,
    /// True while the folder is the hidden auto folder of a quick meeting.
    #[serde(default)]
    pub folder_auto: bool,
    /// True when this is a saved meeting opened for reading.
    pub read_only: bool,
    /// Current live mode (server-confirmed). A saved meeting keeps its mode.
    #[serde(default)]
    pub mode: MeetingMode,
}

/// A folder the call prompt offers to continue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedFolder {
    /// Local folder id.
    pub id: String,
    /// Folder name shown in the button and the tooltip.
    pub name: String,
}

/// A folder the overlay offers to share with FinalClues. Shown once per call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePrompt {
    /// Folder name, shown in the title.
    pub name: String,
    /// Path shortened with `~` for the user's home.
    pub path: String,
    /// How it was found: `editor`, `terminal` or `recent_repo`.
    pub source: String,
    /// App that produced the candidate, for example `Cursor`.
    pub app_name: String,
}

/// The folder currently shared, for the status-bar chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFolder {
    /// Folder name.
    pub name: String,
    /// Number of source files shared.
    pub files: u32,
    /// How the folder was chosen.
    pub source: WorkspaceSource,
}

/// A non-blocking notice that a folder was shared automatically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareNotice {
    /// Folder name.
    pub name: String,
    /// How the folder was chosen.
    pub source: WorkspaceSource,
}

/// The "Connect <name>? Read-only." prompt of the code coach (C14 §1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPrompt {
    /// Folder name, shown in the title.
    pub name: String,
    /// Path shortened with `~`; never the full path.
    pub path: String,
    /// App that produced the candidate, for example `Cursor`.
    pub app_name: String,
}

/// A project the coach found but has not connected, for the header chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedProject {
    /// Folder name only (never the path).
    pub name: String,
}

/// What produced a [`CallPrompt`], so the page can word it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CallPromptSource {
    /// A call the detector noticed (the default, and the pre-existing shape).
    #[default]
    Detected,
    /// The user asked to listen while no meeting was active.
    Manual,
    /// An active meeting has been silent for a while.
    Silence,
}

/// A prompt offered before a meeting starts. It never starts anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallPrompt {
    /// Human name of the meeting app, for example "Zoom". Empty for a manual
    /// prompt (there is no detected app).
    pub app: String,
    /// A title for the meeting, for example "Zoom call". Empty for a manual
    /// prompt.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The folder to continue, when one is known and suggestions are on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_folder: Option<SuggestedFolder>,
    /// Detected call, a manual listen request, or a silence prompt.
    #[serde(default)]
    pub source: CallPromptSource,
    /// For a `silence` prompt: how many silent minutes triggered it. `0` for
    /// every other source and omitted from the wire.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub silence_minutes: u32,
}

/// `skip_serializing_if` for the `silence_minutes` field.
fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl CallPrompt {
    /// A prompt for a detected `app` with an optional learned folder.
    pub fn new(
        app: impl Into<String>,
        title: impl Into<String>,
        suggested_folder: Option<SuggestedFolder>,
    ) -> Self {
        Self {
            app: app.into(),
            title: title.into(),
            suggested_folder,
            source: CallPromptSource::Detected,
            silence_minutes: 0,
        }
    }

    /// The prompt shown when the user asks to listen with no active meeting.
    /// It offers a series or a quick meeting; nothing starts until picked.
    pub fn manual(suggested_folder: Option<SuggestedFolder>) -> Self {
        Self {
            app: String::new(),
            title: String::new(),
            suggested_folder,
            source: CallPromptSource::Manual,
            silence_minutes: 0,
        }
    }

    /// The prompt shown after `minutes` of silence in an active meeting. It
    /// offers to end the meeting or keep going; nothing happens until picked.
    pub fn silence(minutes: u32) -> Self {
        Self {
            app: String::new(),
            title: String::new(),
            suggested_folder: None,
            source: CallPromptSource::Silence,
            silence_minutes: minutes,
        }
    }
}

/// Everything the overlay page renders.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayState {
    /// The visible route/view.
    pub route: Route,
    /// The meeting shown on the meeting route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meeting: Option<MeetingHeader>,
    /// The detected-call prompt, until dismissed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<CallPrompt>,
    /// A folder the app offers to share with FinalClues (once per call).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_prompt: Option<SharePrompt>,
    /// The folder currently shared, for the status-bar chip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedFolder>,
    /// A non-blocking "sharing <name> (from this Series)" notice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_notice: Option<ShareNotice>,
    /// The coach's "Connect <name>? Read-only." prompt, until answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_prompt: Option<ProjectPrompt>,
    /// A project the coach found but did not connect, for the header chip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_project: Option<DetectedProject>,
    /// Realtime connection state.
    pub connection: Connection,
    /// True while the app listens to the call.
    pub listening: bool,
    /// Speech-to-text engine the server last reported, empty if unknown.
    pub speech_engine: String,
    /// True when that engine only transcribes after each pause.
    pub speech_slow: bool,
    /// True when an account is stored (C8).
    pub signed_in: bool,
    /// Signed-in email, when known.
    pub email: String,
    /// Balance line formatted by `foxai_core::balance`.
    pub balance: String,
    /// True when the balance blocks the session (out of minutes/credits).
    pub balance_warning: bool,
    /// True when the privacy notice is not accepted yet (C5).
    pub notice_pending: bool,
    /// True while the first-run cloud-memory notice is up.
    #[serde(skip)]
    memory_notice: bool,
    /// Stealth mode: clicks pass through, so the shortcuts drive everything.
    pub stealth: bool,
    /// Accelerator of the `toggle_voice` shortcut, shown in the idle hint.
    pub listen_shortcut: String,
    /// Accelerator of the `toggle_mode` shortcut, shown in Notes mode.
    pub mode_shortcut: String,
    /// Accelerator of the `cycle_tabs` shortcut, shown next to the detail tabs.
    pub cycle_tabs_shortcut: String,
    /// Accelerator of the `screenshot` shortcut, shown on the camera button.
    pub screenshot_shortcut: String,
    /// The in-overlay device login, when one is running or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignInInfo>,
    /// The card to show, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<Card>,
    /// The sticky card set by a fatal or capture failure.
    #[serde(skip)]
    fatal: Option<Card>,
    /// The card for a capture (permission/helper) failure.
    #[serde(skip)]
    capture: Option<Card>,
    /// True while the permission checklist is open.
    #[serde(skip)]
    permissions: bool,
}

/// The card for the current fields, highest priority first.
///
/// Signed out beats everything (there is nothing else to do), then the notice,
/// then the sticky fatal/capture cards, then the connection, and finally the
/// idle hint. A recovered state clears its own card.
pub fn card_for(state: &OverlayState) -> Option<Card> {
    if !state.signed_in {
        return Some(Card::new(
            CardKind::SignedOut,
            SIGNED_OUT_MESSAGE,
            Some(SIGNED_OUT_HINT.to_owned()),
        ));
    }
    if state.notice_pending {
        return Some(Card::new(
            CardKind::Notice,
            NOTICE_MESSAGE,
            Some(NOTICE_HINT.to_owned()),
        ));
    }
    if state.memory_notice {
        return Some(Card::new(
            CardKind::MemoryNotice,
            MEMORY_NOTICE_MESSAGE,
            Some(MEMORY_NOTICE_HINT.to_owned()),
        ));
    }
    if let Some(card) = &state.fatal {
        return Some(card.clone());
    }
    if state.permissions {
        return Some(Card::new(
            CardKind::Permissions,
            "Let FinalClues hear and see",
            Some("macOS asks once for each. You can change them later.".to_owned()),
        ));
    }
    if let Some(card) = &state.capture {
        return Some(card.clone());
    }
    match state.connection {
        Connection::Reconnecting => {
            return Some(Card::new(
                CardKind::Reconnecting,
                "Connection lost — reconnecting…",
                None,
            ));
        }
        Connection::Offline => {
            return Some(Card::new(
                CardKind::Offline,
                "Can’t reach the FinalClues server.",
                Some("Check your connection, then retry.".to_owned()),
            ));
        }
        Connection::Connecting | Connection::Connected => {}
    }
    if state.connection == Connection::Connected
        && !state.listening
        && state.route == Route::Meeting
    {
        return Some(idle_card(&state.listen_shortcut));
    }
    None
}

/// The idle hint: the listen shortcut and the `fclues listen` alternative.
pub fn idle_card(shortcut: &str) -> Card {
    let hint = if shortcut.trim().is_empty() {
        IDLE_WITHOUT_SHORTCUT.to_owned()
    } else {
        format!("Press {shortcut} or run `fclues listen` to start listening.")
    };
    Card::new(CardKind::Idle, "Ready when you are.", Some(hint))
}

/// The card for a failed microphone/system-audio capture.
pub fn capture_card(error: &AudioError) -> Card {
    match error {
        AudioError::HelperMissing(_) => Card::new(
            CardKind::HelperMissing,
            "The audio helper isn’t installed.",
            Some("Build it with native/macos-audio-tap/build.sh, then retry.".to_owned()),
        ),
        AudioError::PermissionDenied { .. } => Card::new(
            CardKind::Microphone,
            "Recording access was denied.",
            Some(format!(
                "macOS gives Microphone access to the app you started FinalClues from ({}). Allow it in System Settings › Privacy & Security, then retry.",
                permission_owner()
            )),
        ),
        other => Card::new(
            CardKind::Problem,
            "Listening could not start.",
            Some(format!("{other} Retry when you are ready.")),
        ),
    }
}

/// The card for a failed screenshot.
pub fn capture_error_card(error: &CaptureError) -> Card {
    match error {
        CaptureError::PermissionDenied { .. } => Card::new(
            CardKind::ScreenRecording,
            "Screen recording access was denied.",
            Some(format!(
                "macOS gives Screen Recording access to the app you started FinalClues from ({}). Allow it in System Settings › Privacy & Security › Screen Recording, then retry.",
                permission_owner()
            )),
        ),
        other => Card::new(
            CardKind::Problem,
            "The screenshot could not be taken.",
            Some(format!("{other} Retry when you are ready.")),
        ),
    }
}

/// The app macOS asks about for capture permissions, or a generic fallback.
fn permission_owner() -> String {
    foxai_core::platform::permission_owner_name().unwrap_or_else(|| "your terminal app".to_owned())
}

/// What the app does for a fatal realtime reason.
#[derive(Debug, Clone, PartialEq)]
pub enum FatalOutcome {
    /// The notice must be accepted (C5); the overlay offers Accept.
    Notice {
        /// Server message.
        message: String,
    },
    /// The account is gone (revoked `4401`); clear it and show the signed-out
    /// card.
    SignedOut,
    /// Show this card in the overlay. `stop` means the client will not
    /// reconnect.
    Card {
        /// The card to show.
        card: Card,
        /// True when the session stays closed.
        stop: bool,
    },
}

/// Map a [`FatalReason`] to the overlay card the user sees.
pub fn fatal_outcome(reason: &FatalReason) -> FatalOutcome {
    match reason {
        FatalReason::Notice { message } => FatalOutcome::Notice {
            message: message.clone(),
        },
        FatalReason::NeedsLogin | FatalReason::Revoked => FatalOutcome::SignedOut,
        FatalReason::Plan { message } => FatalOutcome::Card {
            card: Card::new(
                CardKind::OutOfCredits,
                "You have no voice minutes left.",
                Some(format!("{message} Add credits to keep going.")),
            ),
            stop: false,
        },
        FatalReason::Limit { message } => FatalOutcome::Card {
            card: Card::new(
                CardKind::OutOfCredits,
                "Your voice minutes are used up.",
                Some(format!("{message} Add credits to keep going.")),
            ),
            stop: false,
        },
        FatalReason::Replaced => FatalOutcome::Card {
            card: Card::new(
                CardKind::Replaced,
                "FinalClues is running on another device for this account.",
                Some("Quit here, or sign in again on this device later.".to_owned()),
            ),
            stop: true,
        },
        FatalReason::UpgradeRequired { minimum } => FatalOutcome::Card {
            card: Card::new(
                CardKind::UpdateRequired,
                "This version is out of date.",
                Some(format!(
                    "Run `fclues update` (needs at least {minimum}), then restart."
                )),
            ),
            stop: false,
        },
        FatalReason::Protocol { message } => FatalOutcome::Card {
            card: Card::new(
                CardKind::Problem,
                "The session could not continue.",
                Some(format!("{message} Retry to reconnect.")),
            ),
            stop: true,
        },
        // `FatalReason` is non-exhaustive: a future reason is shown as a
        // generic card instead of crashing.
        _ => FatalOutcome::Card {
            card: Card::new(
                CardKind::Problem,
                "The session ended unexpectedly.",
                Some("Retry to reconnect.".to_owned()),
            ),
            stop: true,
        },
    }
}

/// The overlay state shared by the session, the commands and the page.
#[derive(Debug)]
pub struct OverlayStore {
    state: Mutex<OverlayState>,
    click_through: AtomicBool,
    /// Bumped on every successful sign-in. A connection attempt records the
    /// value it started with, so an auth failure from an attempt that began
    /// before the latest sign-in (a stale `hello.error`) is ignored instead of
    /// signing the freshly signed-in user back out.
    sign_in_generation: AtomicU64,
}

/// Log a `signed_in` transition. `reason` names the cause; tokens and the email
/// are never logged.
fn log_signed_in_change(from: bool, to: bool, reason: &str) {
    if from != to {
        tracing::info!(signed_in = to, reason, "sign-in state changed");
    }
}

impl OverlayStore {
    /// Create the store from the account and configuration known at startup.
    pub fn new(signed_in: bool, email: &str, listen_shortcut: &str, click_through: bool) -> Self {
        let state = OverlayState {
            signed_in,
            email: email.to_owned(),
            listen_shortcut: listen_shortcut.to_owned(),
            stealth: click_through,
            ..OverlayState::default()
        };
        Self {
            state: Mutex::new(state),
            click_through: AtomicBool::new(click_through),
            sign_in_generation: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OverlayState> {
        self.state
            .lock()
            .expect("overlay state mutex is not poisoned")
    }

    /// The state the page renders, with the card resolved.
    pub fn snapshot(&self) -> OverlayState {
        let mut state = self.lock().clone();
        state.card = card_for(&state);
        state
    }

    /// Apply `update` and return the resolved snapshot.
    pub fn update<F: FnOnce(&mut OverlayState)>(&self, update: F) -> OverlayState {
        {
            let mut state = self.lock();
            update(&mut state);
        }
        self.snapshot()
    }

    /// Apply `update` and return the snapshot, but only when it changed.
    pub fn update_if<F: FnOnce(&mut OverlayState) -> bool>(
        &self,
        update: F,
    ) -> Option<OverlayState> {
        let changed = {
            let mut state = self.lock();
            update(&mut state)
        };
        changed.then(|| self.snapshot())
    }

    /// Whether the overlay must take the mouse while a card with buttons is
    /// shown even though `ui.click_through` is on.
    pub fn wants_pointer(&self) -> bool {
        self.snapshot().card.is_some_and(|card| card.has_actions())
    }

    /// The configured `ui.click_through`.
    pub fn click_through(&self) -> bool {
        self.click_through.load(Ordering::Acquire)
    }

    /// Remember the configured click-through value.
    pub fn set_click_through(&self, click_through: bool) {
        self.click_through.store(click_through, Ordering::Release);
        self.lock().stealth = click_through;
    }

    /// The visible route.
    pub fn route(&self) -> Route {
        self.lock().route
    }

    /// True only on the live meeting route (not the saved/read-only one).
    /// Home, Settings and a saved meeting are solid and take the whole mouse.
    pub fn is_live_meeting(&self) -> bool {
        let state = self.lock();
        state.route == Route::Meeting
            && state
                .meeting
                .as_ref()
                .is_none_or(|meeting| !meeting.read_only)
    }

    /// True when the window shows the narrow home start card.
    ///
    /// The meeting route keeps the wider reading layout. Home, and the settings
    /// view that renders inline in the home overlay, are one column, so the
    /// window shrinks to them (see `layout`).
    pub fn is_compact(&self) -> bool {
        self.lock().route != Route::Meeting
    }

    /// Switch the visible route (home, live meeting, settings).
    pub fn set_route(&self, route: Route) -> OverlayState {
        self.update(|state| state.route = route)
    }

    /// Set (or clear) the meeting shown by the meeting route.
    pub fn set_meeting(&self, meeting: Option<MeetingHeader>) -> OverlayState {
        self.update(|state| state.meeting = meeting)
    }

    /// Show or dismiss the detected-call prompt.
    pub fn set_call(&self, call: Option<CallPrompt>) -> OverlayState {
        self.update(|state| state.call = call)
    }

    /// Show or dismiss the "share this folder" prompt.
    pub fn set_share_prompt(&self, prompt: Option<SharePrompt>) -> OverlayState {
        self.update(|state| state.share_prompt = prompt)
    }

    /// Show, update or clear the shared-folder chip.
    pub fn set_shared(&self, shared: Option<SharedFolder>) -> OverlayState {
        self.update(|state| state.shared = shared)
    }

    /// Show or clear the automatic-share notice.
    pub fn set_share_notice(&self, notice: Option<ShareNotice>) -> OverlayState {
        self.update(|state| state.share_notice = notice)
    }

    /// Show or clear the coach's "Connect <name>? Read-only." prompt.
    pub fn set_project_prompt(&self, prompt: Option<ProjectPrompt>) -> OverlayState {
        self.update(|state| {
            if prompt.is_some() {
                state.detected_project = None;
            }
            state.project_prompt = prompt;
        })
    }

    /// Remember (or clear) the folder the header chip offers to connect.
    pub fn set_detected_project(&self, project: Option<DetectedProject>) -> OverlayState {
        self.update(|state| state.detected_project = project)
    }

    /// Update the connection state; a connection that comes back clears the
    /// fatal and notice cards.
    pub fn set_connection(&self, connection: Connection) -> OverlayState {
        self.update(|state| {
            state.connection = connection;
            if connection == Connection::Connected {
                state.fatal = None;
                state.notice_pending = false;
            }
        })
    }

    /// Update the listening state; a later successful start clears a capture
    /// card.
    pub fn set_listening(&self, listening: bool) -> OverlayState {
        self.update(|state| {
            state.listening = listening;
            if listening {
                state.capture = None;
            }
        })
    }

    /// Update the account shown by the status bar.
    pub fn set_account(&self, signed_in: bool, email: &str) -> OverlayState {
        self.update(|state| {
            if state.signed_in != signed_in {
                log_signed_in_change(state.signed_in, signed_in, "account refresh");
                state.signed_in = signed_in;
                if !signed_in {
                    state.sign_in = None;
                }
            }
            if signed_in && !email.is_empty() {
                state.email = email.to_owned();
            }
        })
    }

    /// Remember (or clear) the out-of-credits warning in the status bar.
    pub fn set_balance_warning(&self, warning: bool, balance: &str) -> OverlayState {
        self.update(|state| {
            state.balance_warning = warning;
            if !balance.is_empty() {
                state.balance = balance.to_owned();
            }
        })
    }

    /// Show or clear the privacy notice card.
    pub fn set_notice_pending(&self, pending: bool) -> OverlayState {
        self.update(|state| state.notice_pending = pending)
    }

    /// Show or clear the first-run cloud-memory notice.
    pub fn set_memory_notice(&self, pending: bool) -> OverlayState {
        self.update(|state| state.memory_notice = pending)
    }

    /// Open or close the permission checklist.
    pub fn set_permissions(&self, open: bool) -> OverlayState {
        self.update(|state| {
            state.permissions = open;
            state.capture = None;
        })
    }

    /// Show a capture (permission/helper) card.
    pub fn set_capture_card(&self, card: Card) -> OverlayState {
        self.update(|state| state.capture = Some(card))
    }

    /// Clear the capture card when the problem is gone.
    pub fn clear_capture_card(&self) -> OverlayState {
        self.update(|state| state.capture = None)
    }

    /// Show a sticky card (fatal reasons).
    pub fn set_fatal_card(&self, card: Card) -> OverlayState {
        self.update(|state| state.fatal = Some(card))
    }

    /// Clear the sticky card when its state recovers.
    pub fn clear_fatal_card(&self) -> OverlayState {
        self.update(|state| state.fatal = None)
    }

    /// Start (or fail) the in-overlay device login.
    pub fn set_sign_in(&self, sign_in: Option<SignInInfo>) -> OverlayState {
        self.update(|state| state.sign_in = sign_in)
    }

    /// Move the running device login to a new phase.
    pub fn set_sign_in_phase(&self, phase: SignInPhase) -> OverlayState {
        self.update(|state| {
            if let Some(sign_in) = state.sign_in.as_mut() {
                sign_in.phase = phase;
            }
        })
    }

    /// Finish the device login successfully.
    pub fn sign_in_succeeded(&self, email: &str) -> OverlayState {
        // A fresh sign-in invalidates any auth failure still in flight from an
        // earlier connection attempt.
        self.sign_in_generation.fetch_add(1, Ordering::AcqRel);
        self.update(|state| {
            log_signed_in_change(state.signed_in, true, "device sign-in completed");
            state.sign_in = None;
            state.signed_in = true;
            state.email = email.to_owned();
            state.connection = Connection::Connecting;
        })
    }

    /// The current sign-in generation (see the field).
    pub fn sign_in_generation(&self) -> u64 {
        self.sign_in_generation.load(Ordering::Acquire)
    }

    /// True when an auth failure stamped with `attempt_generation` belongs to a
    /// connection attempt that started before the latest sign-in. Such a
    /// failure must not sign the user back out.
    pub fn auth_failure_is_stale(&self, attempt_generation: u64) -> bool {
        attempt_generation < self.sign_in_generation()
    }

    /// The accelerator shown in the idle hint.
    pub fn set_listen_shortcut(&self, shortcut: &str) -> OverlayState {
        self.update(|state| state.listen_shortcut = shortcut.to_owned())
    }

    /// The accelerator shown in the Notes-mode empty state.
    pub fn set_mode_shortcut(&self, shortcut: &str) -> OverlayState {
        self.update(|state| state.mode_shortcut = shortcut.to_owned())
    }

    /// The accelerator shown next to the overlay's detail tabs.
    pub fn set_cycle_tabs_shortcut(&self, shortcut: &str) -> OverlayState {
        self.update(|state| state.cycle_tabs_shortcut = shortcut.to_owned())
    }

    /// The accelerator shown on the camera button.
    pub fn set_screenshot_shortcut(&self, shortcut: &str) -> OverlayState {
        self.update(|state| state.screenshot_shortcut = shortcut.to_owned())
    }

    /// Apply the server-confirmed mode to the meeting on screen.
    pub fn set_meeting_mode(&self, mode: MeetingMode) -> Option<OverlayState> {
        self.update_if(|state| match state.meeting.as_mut() {
            Some(meeting) if meeting.mode != mode => {
                meeting.mode = mode;
                true
            }
            _ => false,
        })
    }

    /// Like [`Self::observe_frame`], but for a frame that arrived on a specific
    /// connection attempt.
    ///
    /// An auth failure from a connection attempt that began before the latest
    /// sign-in is stale — the account is fine — so it is dropped instead of
    /// flipping the UI back to the sign-in screen.
    pub fn observe_frame_from(
        &self,
        frame: &ServerFrame,
        attempt_generation: u64,
    ) -> Option<OverlayState> {
        if let ServerFrame::HelloError(error) = frame
            && error.code == "auth"
            && self.auth_failure_is_stale(attempt_generation)
        {
            tracing::info!("ignoring a stale auth failure from before the latest sign-in");
            return None;
        }
        self.observe_frame(frame)
    }

    /// Apply the parts of a server frame the overlay state depends on.
    ///
    /// Returns the new state when something changed, so the caller only sends
    /// an `overlay-state` event when it matters (transcript frames arrive in
    /// bursts).
    pub fn observe_frame(&self, frame: &ServerFrame) -> Option<OverlayState> {
        self.update_if(|state| match frame {
            ServerFrame::HelloOk(hello) => {
                log_signed_in_change(state.signed_in, true, "hello.ok");
                state.signed_in = true;
                state.connection = Connection::Connected;
                state.fatal = None;
                state.notice_pending = false;
                state.balance_warning = hello.mins_left == 0;
                true
            }
            ServerFrame::HelloError(error) => match error.code.as_str() {
                "auth" => {
                    log_signed_in_change(state.signed_in, false, "hello.error auth");
                    state.signed_in = false;
                    state.connection = Connection::Connecting;
                    true
                }
                "upgrade" => {
                    state.fatal = Some(Card::new(
                        CardKind::UpdateRequired,
                        "This version is out of date.",
                        Some(format!(
                            "Run `fclues update` (needs at least {}), then restart.",
                            error.message
                        )),
                    ));
                    true
                }
                "notice" => {
                    state.notice_pending = true;
                    true
                }
                "plan" | "limit" => {
                    state.balance_warning = true;
                    state.fatal = Some(Card::new(
                        CardKind::OutOfCredits,
                        "Your voice minutes are used up.",
                        Some(format!("{} Add credits to keep going.", error.message)),
                    ));
                    true
                }
                _ => false,
            },
            ServerFrame::Status(status) => {
                let component = status
                    .extra
                    .get("component")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if component != "plan" {
                    return false;
                }
                let limited = status.state == "limit";
                let showing_credits =
                    state.fatal.as_ref().map(|card| card.kind) == Some(CardKind::OutOfCredits);
                if limited {
                    state.balance_warning = true;
                    state.fatal = Some(Card::new(
                        CardKind::OutOfCredits,
                        "Your voice minutes are used up.",
                        Some(format!("{} Add credits to keep going.", status.message)),
                    ));
                    true
                } else if showing_credits {
                    // The plan recovered: drop the stale card.
                    state.balance_warning = false;
                    state.fatal = None;
                    true
                } else {
                    state.balance_warning = false;
                    false
                }
            }
            ServerFrame::VoiceStatus(voice) => {
                let listening = voice.state == "starting" || voice.state == "listening";
                let mut changed = state.listening != listening;
                state.listening = listening;
                if let Some((engine, live)) = speech_engine(voice) {
                    changed |= state.speech_engine != engine || state.speech_slow == live;
                    state.speech_engine = engine.to_owned();
                    state.speech_slow = !live;
                }
                changed
            }
            _ => false,
        })
    }
}

/// The engine and "transcribes live" flag a `voice.status` names, if any.
pub fn speech_engine(voice: &crate::frames::VoiceStatus) -> Option<(&str, bool)> {
    let engine = voice.extra.get("engine")?.as_str()?;
    let live = voice.extra.get("live")?.as_bool()?;
    (!engine.is_empty()).then_some((engine, live))
}

/// Send the current overlay state to the overlay page.
pub fn publish(emitter: &dyn WindowEmitter, store: &OverlayStore) -> OverlayState {
    let state = store.snapshot();
    match serde_json::to_value(&state) {
        Ok(value) => emitter.emit(WindowTarget::Overlay, "overlay-state", value),
        Err(error) => tracing::warn!(error = %error, "could not serialise the overlay state"),
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::ServerFrame;
    use serde_json::json;

    fn connected() -> OverlayState {
        OverlayState {
            route: Route::Meeting,
            connection: Connection::Connected,
            signed_in: true,
            listening: true,
            email: "me@example.com".to_owned(),
            listen_shortcut: "Alt+R".to_owned(),
            ..OverlayState::default()
        }
    }

    fn card_kind(state: &OverlayState) -> Option<CardKind> {
        card_for(state).map(|card| card.kind)
    }

    #[test]
    fn signing_out_beats_every_other_card() {
        let mut state = connected();
        state.signed_in = false;
        state.notice_pending = true;
        state.connection = Connection::Offline;
        state.fatal = Some(Card::new(CardKind::Problem, "x", None));
        assert_eq!(card_kind(&state), Some(CardKind::SignedOut));
    }

    #[test]
    fn notice_beats_credits_and_connection() {
        let mut state = connected();
        state.notice_pending = true;
        state.fatal = Some(Card::new(CardKind::OutOfCredits, "x", None));
        assert_eq!(card_kind(&state), Some(CardKind::Notice));
    }

    #[test]
    fn the_memory_notice_gates_the_first_folder_meeting() {
        let mut state = connected();
        state.memory_notice = true;
        state.connection = Connection::Offline;
        let card = card_for(&state).expect("memory notice card");
        assert_eq!(card.kind, CardKind::MemoryNotice);
        assert!(
            card.has_actions(),
            "the I understand button needs the mouse"
        );
        assert!(card.hint.unwrap().contains("account"));

        let store = OverlayStore::new(true, "me@example.com", "Alt+R", true);
        store.set_memory_notice(true);
        assert_eq!(
            store.snapshot().card.map(|card| card.kind),
            Some(CardKind::MemoryNotice)
        );
        store.set_memory_notice(false);
        assert_ne!(
            store.snapshot().card.map(|card| card.kind),
            Some(CardKind::MemoryNotice)
        );
        let value = serde_json::to_value(Card {
            kind: CardKind::MemoryNotice,
            message: MEMORY_NOTICE_MESSAGE.to_owned(),
            hint: Some(MEMORY_NOTICE_HINT.to_owned()),
        })
        .expect("serialises");
        assert_eq!(value["kind"], "memory-notice");
    }

    #[test]
    fn fatal_cards_beat_capture_and_connection() {
        let mut state = connected();
        state.fatal = Some(Card::new(CardKind::OutOfCredits, "x", None));
        state.capture = Some(Card::new(CardKind::Microphone, "x", None));
        state.connection = Connection::Offline;
        assert_eq!(card_kind(&state), Some(CardKind::OutOfCredits));

        state.fatal = None;
        assert_eq!(card_kind(&state), Some(CardKind::Microphone));
    }

    #[test]
    fn connection_cards_only_when_the_connection_is_down() {
        let mut state = connected();
        state.listening = false;
        state.connection = Connection::Reconnecting;
        assert_eq!(card_kind(&state), Some(CardKind::Reconnecting));
        state.connection = Connection::Offline;
        assert_eq!(card_kind(&state), Some(CardKind::Offline));

        // Connecting (first attempt) shows no card: it is not an error yet.
        state.connection = Connection::Connecting;
        assert_eq!(card_kind(&state), None);
    }

    #[test]
    fn idle_hint_only_when_connected_and_not_listening() {
        let mut state = connected();
        state.listening = false;
        let card = card_for(&state).expect("idle card");
        assert_eq!(card.kind, CardKind::Idle);
        assert!(!card.has_actions(), "the idle hint never takes the mouse");
        assert!(card.hint.unwrap().contains("Alt+R"));

        state.listening = true;
        assert_eq!(card_kind(&state), None);

        // Without a configured shortcut the hint names the CLI instead.
        let card = idle_card("");
        assert!(card.hint.unwrap().contains("fclues listen"));
    }

    #[test]
    fn frames_update_the_state_and_recover_the_cards() {
        let store = OverlayStore::new(true, "me@example.com", "Alt+R", true);

        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "hello.error", "code": "notice", "message": "accept v3"}),
        ));
        assert_eq!(
            store.snapshot().card.map(|c| c.kind),
            Some(CardKind::Notice)
        );

        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "hello.ok", "session_id": "s", "resumed": false,
                   "server_version": "1", "mins_left": 120, "token_expires_at": 1}),
        ));
        let state = store.snapshot();
        assert_eq!(state.connection, Connection::Connected);
        assert!(!state.notice_pending, "a successful handshake clears it");
        assert!(state.signed_in);
        assert!(!state.balance_warning);
    }

    #[test]
    fn out_of_credits_frames_set_and_clear_the_warning() {
        let store = OverlayStore::new(true, "me@example.com", "Alt+R", true);

        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "hello.error", "code": "limit", "message": "0 minutes left"}),
        ));
        let state = store.snapshot();
        assert_eq!(state.card.map(|c| c.kind), Some(CardKind::OutOfCredits));
        assert!(state.balance_warning);

        // A later status frame says the plan recovered.
        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "status", "component": "plan", "state": "ok", "message": "fine"}),
        ));
        let state = store.snapshot();
        assert!(!state.balance_warning);
        assert_ne!(state.card.map(|c| c.kind), Some(CardKind::OutOfCredits));
    }

    #[test]
    fn hello_error_auth_signs_out_and_upgrade_asks_for_an_update() {
        let store = OverlayStore::new(true, "me@example.com", "Alt+R", true);
        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "hello.error", "code": "upgrade", "message": "0.3.0"}),
        ));
        let card = store.snapshot().card.expect("card");
        assert_eq!(card.kind, CardKind::UpdateRequired);
        assert!(card.hint.unwrap().contains("fclues update"));

        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "hello.error", "code": "auth", "message": "expired"}),
        ));
        let state = store.snapshot();
        assert!(!state.signed_in);
        assert_eq!(state.card.map(|c| c.kind), Some(CardKind::SignedOut));
    }

    #[test]
    fn a_stale_auth_failure_does_not_sign_the_user_back_out() {
        let store = OverlayStore::new(false, "", "Alt+R", true);
        // The connection attempt started before sign-in (generation 0).
        let attempt = store.sign_in_generation();
        store.sign_in_succeeded("me@example.com");
        assert!(store.snapshot().signed_in);
        assert!(
            store.sign_in_generation() > attempt,
            "sign-in bumps the generation"
        );

        // A `hello.error auth` from the old attempt is stale: ignored.
        let auth = ServerFrame::from_value(
            json!({"type": "hello.error", "code": "auth", "message": "expired"}),
        );
        assert!(store.observe_frame_from(&auth, attempt).is_none());
        let state = store.snapshot();
        assert!(state.signed_in, "the fresh sign-in is kept");
        assert_ne!(state.card.map(|c| c.kind), Some(CardKind::SignedOut));

        // An auth failure on the current attempt still signs out.
        store.observe_frame_from(&auth, store.sign_in_generation());
        assert!(!store.snapshot().signed_in);
    }

    #[test]
    fn a_successful_sign_in_stays_signed_in_when_refreshed() {
        let store = OverlayStore::new(false, "", "Alt+R", true);
        store.sign_in_succeeded("me@example.com");
        // What `refresh_account` does on the next supervisor pass with the
        // same stored token.
        store.set_account(true, "me@example.com");
        let state = store.snapshot();
        assert!(state.signed_in);
        assert_eq!(state.email, "me@example.com");
        assert_ne!(state.card.map(|c| c.kind), Some(CardKind::SignedOut));
    }

    #[test]
    fn voice_status_tracks_listening() {
        let store = OverlayStore::new(true, "", "Alt+R", true);
        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "voice.status", "state": "listening", "message": ""}),
        ));
        assert!(store.snapshot().listening);
        store.observe_frame(&ServerFrame::from_value(
            json!({"type": "voice.status", "state": "idle", "message": ""}),
        ));
        assert!(!store.snapshot().listening);
    }

    #[test]
    fn a_reconnected_session_clears_the_fatal_card() {
        let store = OverlayStore::new(true, "", "Alt+R", true);
        store.set_fatal_card(Card::new(CardKind::OutOfCredits, "x", None));
        assert_eq!(
            store.snapshot().card.map(|c| c.kind),
            Some(CardKind::OutOfCredits)
        );
        store.set_connection(Connection::Connected);
        assert_ne!(
            store.snapshot().card.map(|c| c.kind),
            Some(CardKind::OutOfCredits)
        );
    }

    #[test]
    fn a_capture_card_clears_when_listening_starts() {
        let store = OverlayStore::new(true, "", "Alt+R", true);
        store.set_connection(Connection::Connected);
        store.set_capture_card(capture_card(&AudioError::Unsupported));
        assert_eq!(
            store.snapshot().card.map(|c| c.kind),
            Some(CardKind::Problem)
        );
        store.set_listening(true);
        assert!(store.snapshot().card.is_none());
    }

    #[test]
    fn only_cards_with_buttons_want_the_pointer() {
        let store = OverlayStore::new(false, "", "Alt+R", true);
        // Signed out: the Sign in button needs clicks.
        assert!(store.wants_pointer());
        store.set_account(true, "me@example.com");
        store.set_connection(Connection::Connected);
        store.set_listening(false);
        // Connected and idle: only the hint, so clicks pass through.
        assert!(!store.wants_pointer());

        store.set_capture_card(capture_card(&AudioError::HelperMissing(
            std::path::PathBuf::from("/x"),
        )));
        assert!(store.wants_pointer());
    }

    #[test]
    fn only_a_live_meeting_is_the_glass_route() {
        let store = OverlayStore::new(true, "", "Alt+R", false);
        assert!(!store.is_live_meeting(), "home is solid");
        store.set_route(Route::Meeting);
        // A meeting route without a header is still the live overlay.
        assert!(store.is_live_meeting());
        store.set_meeting(Some(MeetingHeader {
            id: "m1".to_owned(),
            title: "Weekly".to_owned(),
            folder_id: "f-work".to_owned(),
            folder_name: "Work".to_owned(),
            folder_auto: false,
            read_only: false,
            mode: MeetingMode::Assist,
        }));
        assert!(store.is_live_meeting());
        store.set_meeting(Some(MeetingHeader {
            id: "m1".to_owned(),
            title: "Weekly".to_owned(),
            folder_id: "f-work".to_owned(),
            folder_name: "Work".to_owned(),
            folder_auto: false,
            read_only: true,
            mode: MeetingMode::Assist,
        }));
        assert!(!store.is_live_meeting(), "a saved meeting is solid");
        store.set_route(Route::Settings);
        assert!(!store.is_live_meeting(), "settings is solid");
    }

    #[test]
    fn everything_but_the_meeting_is_the_compact_column() {
        let store = OverlayStore::new(true, "", "Alt+R", false);
        assert!(store.is_compact(), "home shows the start card");
        store.set_route(Route::Meeting);
        assert!(!store.is_compact(), "the meeting keeps the wide layout");
        store.set_route(Route::Settings);
        assert!(
            store.is_compact(),
            "settings renders inside the compact home overlay"
        );
        store.set_route(Route::Home);
        assert!(store.is_compact());
    }

    #[test]
    fn sign_in_phases_come_from_the_auth_errors() {
        assert_eq!(
            SignInInfo::failed(&AuthError::LoginDenied).phase,
            SignInPhase::Denied
        );
        assert_eq!(
            SignInInfo::failed(&AuthError::CodeExpired).phase,
            SignInPhase::Expired
        );
        assert_eq!(
            SignInInfo::failed(&AuthError::Cancelled).phase,
            SignInPhase::Cancelled
        );

        let info = SignInInfo::with_code("ABCD-1234", "https://x/device", "https://x/device?c=1");
        assert_eq!(info.phase, SignInPhase::Waiting);
        assert_eq!(info.user_code, "ABCD-1234");
    }

    #[test]
    fn meeting_mode_is_part_of_the_serialized_header() {
        let store = OverlayStore::new(true, "", "Alt+R", false);
        store.set_mode_shortcut("Alt+A");
        store.set_route(Route::Meeting);
        store.set_meeting(Some(MeetingHeader {
            id: "m1".to_owned(),
            title: "Weekly".to_owned(),
            folder_id: "f-work".to_owned(),
            folder_name: "Work".to_owned(),
            folder_auto: false,
            read_only: false,
            mode: MeetingMode::Assist,
        }));
        assert!(store.set_meeting_mode(MeetingMode::Notes).is_some());
        // Repeating the same mode is not a state change (no extra event).
        assert!(store.set_meeting_mode(MeetingMode::Notes).is_none());
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["meeting"]["mode"], "notes");
        assert_eq!(value["modeShortcut"], "Alt+A");
    }

    #[test]
    fn fatal_reasons_map_to_cards() {
        assert_eq!(
            fatal_outcome(&FatalReason::NeedsLogin),
            FatalOutcome::SignedOut
        );
        assert_eq!(
            fatal_outcome(&FatalReason::Revoked),
            FatalOutcome::SignedOut
        );
        assert!(matches!(
            fatal_outcome(&FatalReason::Notice {
                message: "accept v2".to_owned()
            }),
            FatalOutcome::Notice { .. }
        ));

        match fatal_outcome(&FatalReason::Plan {
            message: "no credits".to_owned(),
        }) {
            FatalOutcome::Card { card, stop } => {
                assert_eq!(card.kind, CardKind::OutOfCredits);
                assert!(!stop);
                assert!(card.hint.unwrap().contains("no credits"));
            }
            other => panic!("expected a card, got {other:?}"),
        }

        match fatal_outcome(&FatalReason::Replaced) {
            FatalOutcome::Card { card, stop } => {
                assert_eq!(card.kind, CardKind::Replaced);
                assert!(stop, "a replaced device does not reconnect");
            }
            other => panic!("expected a card, got {other:?}"),
        }

        match fatal_outcome(&FatalReason::UpgradeRequired {
            minimum: "0.2.0".to_owned(),
        }) {
            FatalOutcome::Card { card, .. } => {
                assert_eq!(card.kind, CardKind::UpdateRequired);
                assert!(card.hint.unwrap().contains("fclues update"));
            }
            other => panic!("expected a card, got {other:?}"),
        }
    }

    #[test]
    fn state_serializes_for_the_page() {
        let store = OverlayStore::new(false, "", "Alt+R", true);
        store.set_cycle_tabs_shortcut("Alt+T");
        store.set_screenshot_shortcut("Alt+S");
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["route"], "home");
        assert_eq!(value["connection"], "connecting");
        assert_eq!(value["signedIn"], false);
        assert_eq!(value["listenShortcut"], "Alt+R");
        assert_eq!(value["cycleTabsShortcut"], "Alt+T");
        assert_eq!(value["screenshotShortcut"], "Alt+S");
        assert_eq!(value["card"]["kind"], "signed-out");
        assert!(value["card"]["hint"].is_string());
    }

    #[test]
    fn meeting_and_call_state_serialize_for_the_page() {
        let store = OverlayStore::new(true, "me@example.com", "Alt+R", false);
        store.set_route(Route::Meeting);
        store.set_meeting(Some(MeetingHeader {
            id: "m1".to_owned(),
            title: "Design review".to_owned(),
            folder_id: "f-work".to_owned(),
            folder_name: "Work".to_owned(),
            folder_auto: false,
            read_only: true,
            mode: MeetingMode::Assist,
        }));
        store.set_call(Some(CallPrompt::new(
            "Zoom",
            "Zoom call",
            Some(SuggestedFolder {
                id: "f-work".to_owned(),
                name: "Daily standup".to_owned(),
            }),
        )));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["route"], "meeting");
        assert_eq!(value["meeting"]["title"], "Design review");
        assert_eq!(value["meeting"]["readOnly"], true);
        assert_eq!(value["call"]["app"], "Zoom");
        assert_eq!(value["call"]["title"], "Zoom call");
        assert_eq!(value["call"]["source"], "detected");
        assert_eq!(value["call"]["suggestedFolder"]["id"], "f-work");
        assert_eq!(value["call"]["suggestedFolder"]["name"], "Daily standup");

        // A manual prompt carries no app or title, so the page says "Start
        // listening"; only the source tells the two apart.
        store.set_call(Some(CallPrompt::manual(None)));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["call"]["source"], "manual");
        assert_eq!(value["call"]["app"], "");
        assert!(value["call"].get("title").is_none());
        assert!(value["call"].get("suggestedFolder").is_none());
        assert!(value["call"].get("silenceMinutes").is_none());

        // A silence prompt carries the number of silent minutes.
        store.set_call(Some(CallPrompt::silence(3)));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["call"]["source"], "silence");
        assert_eq!(value["call"]["silenceMinutes"], 3);
        assert!(value["call"].get("title").is_none());
        assert!(value["call"].get("suggestedFolder").is_none());

        store.set_route(Route::Home);
        store.set_meeting(None);
        store.set_call(None);
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["route"], "home");
        assert!(value.get("meeting").is_none());
        assert!(value.get("call").is_none());
    }

    #[test]
    fn share_prompt_shared_chip_and_notice_transition() {
        let store = OverlayStore::new(true, "me@example.com", "Alt+R", false);

        // The offer is hidden until detection finds a folder.
        assert!(store.snapshot().share_prompt.is_none());

        store.set_share_prompt(Some(SharePrompt {
            name: "my-project".to_owned(),
            path: "~/Code/my-project".to_owned(),
            source: "editor".to_owned(),
            app_name: "Cursor".to_owned(),
        }));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["sharePrompt"]["name"], "my-project");
        assert_eq!(value["sharePrompt"]["path"], "~/Code/my-project");
        assert_eq!(value["sharePrompt"]["source"], "editor");
        assert_eq!(value["sharePrompt"]["appName"], "Cursor");
        assert!(value.get("shared").is_none());

        // Accepting replaces the prompt with the chip.
        store.set_share_prompt(None);
        store.set_shared(Some(SharedFolder {
            name: "my-project".to_owned(),
            files: 12,
            source: WorkspaceSource::Detected,
        }));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert!(value.get("sharePrompt").is_none());
        assert_eq!(value["shared"]["name"], "my-project");
        assert_eq!(value["shared"]["files"], 12);
        assert_eq!(value["shared"]["source"], "detected");

        // The automatic-share notice is separate and non-blocking.
        store.set_share_notice(Some(ShareNotice {
            name: "my-project".to_owned(),
            source: WorkspaceSource::Series,
        }));
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert_eq!(value["shareNotice"]["name"], "my-project");
        assert_eq!(value["shareNotice"]["source"], "series");

        // Stopping sharing clears the chip and the notice.
        store.set_shared(None);
        store.set_share_notice(None);
        let value = serde_json::to_value(store.snapshot()).expect("serialises");
        assert!(value.get("shared").is_none());
        assert!(value.get("shareNotice").is_none());
        assert!(value.get("sharePrompt").is_none());
    }
}
