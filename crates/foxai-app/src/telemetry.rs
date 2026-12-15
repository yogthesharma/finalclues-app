//! Telemetry: Sentry crash reports and PostHog usage analytics (contract C11).
//!
//! Two independent things live here, both off unless their build-time key is
//! present (see [`foxai_core::telemetry`]):
//!
//! - **Crash reports (Sentry).** [`init_sentry`] installs the client as early
//!   as possible; [`crate::logging`] adds the `tracing` layer so `error!` becomes
//!   an event and `warn!` a breadcrumb. [`scrub_event`] replaces the home folder
//!   with `~` and drops breadcrumbs from the meeting-overlay/capture modules.
//! - **Usage analytics (PostHog).** A tiny client that batches events to
//!   `POST {host}/batch/`, flushed every 30 s and on quit, dropped when offline.
//!   Every event goes through [`filter_event`], which drops anything outside the
//!   C11 §4 catalog.
//!
//! Nothing here ever blocks a user action: sends happen in the background and
//! their errors are logged and forgotten. No user content is ever read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use foxai_core::config::Config;
use foxai_core::platform;
use foxai_core::telemetry as core;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// PostHog flush interval (C11 §4: flush every 30 s).
const FLUSH_INTERVAL: Duration = Duration::from_secs(30);
/// Queue cap: the oldest queued events are dropped past this many.
const QUEUE_CAP: usize = 500;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

static TELEMETRY: OnceLock<Arc<Telemetry>> = OnceLock::new();
/// True once a Sentry client exists (so `logging` adds the tracing layer).
static SENTRY_ENABLED: AtomicBool = AtomicBool::new(false);
/// The Sentry client, kept so the crash-reports switch can bind/unbind it.
static SENTRY_CLIENT: OnceLock<Option<Arc<sentry::Client>>> = OnceLock::new();
/// Whether crash reports are currently on (checked by `before_send`).
static CRASH_REPORTS: AtomicBool = AtomicBool::new(false);
/// Scope tag that carries the crash-reports switch to the minidump reporter.
const CRASH_REPORTS_TAG: &str = "foxai.crash_reports";

/// Whether a Sentry client is installed.
pub fn sentry_enabled() -> bool {
    SENTRY_ENABLED.load(Ordering::Acquire)
}

/// The telemetry client, once [`init`] ran.
pub fn get() -> Option<&'static Arc<Telemetry>> {
    TELEMETRY.get()
}

// ── Sentry (crash reports) ─────────────────────────────────────────────────

/// Initialize Sentry as early as possible. Returns the guard, which must stay
/// alive until the process exits; `None` when crash reports are unavailable
/// (no DSN, `DO_NOT_TRACK`, a debug build without `FOXAI_TELEMETRY_DEV=1`).
pub fn init_sentry(config: &Config) -> Option<sentry::ClientInitGuard> {
    let dsn = core::sentry_dsn()?;
    let gates = core::Gates::from_env();
    // Opt-out and the release/dev gate are build-wide: if they forbid telemetry
    // there is nothing to enable later, so do not create a client at all.
    if gates.opted_out || !gates.dev_ok() {
        return None;
    }

    let options = sentry::ClientOptions::new()
        .release(format!("foxai-app@{APP_VERSION}"))
        .environment(core::environment())
        .send_default_pii(false)
        .attach_stacktrace(true)
        .traces_sample_rate(0.0)
        // Release health (C11 §8): one application session per run, so Sentry
        // can report crash-free users per `foxai-app@<version>`. Unbinding the
        // client in `set_crash_reports(false)` stops session updates with it.
        .auto_session_tracking(true)
        .session_mode(sentry::SessionMode::Application)
        .before_send(|event| {
            // The crash reporter process can't see the app's switch: the app
            // syncs it as this scope tag (see `set_crash_reports`).
            if event.tags.get(CRASH_REPORTS_TAG).map(String::as_str) == Some("off") {
                return None;
            }
            Some(scrub_event(event))
        });
    // Native crashes (C11 §8): a minidump reporter in a second process, started
    // inside `sentry::init`. That process re-runs this executable and never
    // returns from `sentry::init`. Only when crash reports are on at launch;
    // turning them off later is synced to it as a tag (`set_crash_reports`).
    let options = if config.telemetry.crash_reports {
        options.add_integration(sentry::integrations::minidump::MinidumpIntegration::new())
    } else {
        options
    };

    let guard = sentry::init((dsn, options));
    SENTRY_ENABLED.store(true, Ordering::Release);
    // Remember the client so the crash-reports switch can close and re-enable it
    // without a restart.
    let _ = SENTRY_CLIENT.set(sentry::Hub::main().client());
    set_crash_reports(config.telemetry.crash_reports);
    Some(guard)
}

/// Honour the release-build crash test trigger (C11 §8).
///
/// `FOXAI_TEST_CRASH=panic` panics after Sentry is initialised and
/// `FOXAI_TEST_CRASH=native` aborts the process so the minidump reporter sees a
/// real native crash. Both are ignored unless crash reports are on and a Sentry
/// client is active; any other value is ignored too.
pub fn maybe_test_crash(config: &Config) {
    let Ok(kind) = std::env::var("FOXAI_TEST_CRASH") else {
        return;
    };
    if !sentry_enabled() || !config.telemetry.crash_reports {
        return;
    }
    match kind.as_str() {
        "panic" => panic!("FOXAI_TEST_CRASH=panic (C11 §8 test trigger)"),
        "native" => {
            // A real native crash (SIGABRT): the minidump reporter captures it.
            std::process::abort();
        }
        _ => {}
    }
}

/// Turn crash reporting on or off immediately, binding or closing the client.
pub fn set_crash_reports(on: bool) {
    CRASH_REPORTS.store(on, Ordering::Release);
    // The minidump reporter runs in its own process with its own client: tell
    // it through the integration's scope sync, so `before_send` there drops
    // native crash reports while the switch is off.
    sentry::with_integration(
        |minidump: &sentry::integrations::minidump::MinidumpIntegration, _| {
            minidump.set_tag(
                CRASH_REPORTS_TAG.to_owned(),
                if on { None } else { Some("off".to_owned()) },
            );
        },
    );
    if let Some(Some(client)) = SENTRY_CLIENT.get() {
        if on {
            sentry::Hub::main().bind_client(Some(Arc::clone(client)));
        } else {
            sentry::Hub::main().bind_client(None::<Arc<sentry::Client>>);
        }
    }
}

/// Attach the account id as the Sentry user (or clear it), never anything else.
pub fn sentry_set_user(id: Option<&str>) {
    if !sentry_enabled() {
        return;
    }
    let user = id.map(|id| sentry::protocol::User {
        id: Some(id.to_owned()),
        ..Default::default()
    });
    // The crash reporter process gets the same id, so native crashes count
    // against the right user too.
    sentry::with_integration(
        |minidump: &sentry::integrations::minidump::MinidumpIntegration, _| {
            minidump.set_user(user.clone());
        },
    );
    sentry::configure_scope(|scope| scope.set_user(user));
}

/// Flush the Sentry client, best effort (called on quit).
pub fn flush_sentry() {
    if let Some(Some(client)) = SENTRY_CLIENT.get() {
        client.flush(Some(Duration::from_secs(2)));
    }
}

/// Scrub a Sentry event: home paths to `~`, no local variables, no request
/// bodies, and no breadcrumbs from the content-bearing modules.
fn scrub_event(mut event: sentry::protocol::Event<'static>) -> sentry::protocol::Event<'static> {
    // Never send request bodies or local variables; the crate does not attach
    // locals, but drop a request if one ever appears.
    event.request = None;
    event.tags.clear();
    // The machine's host name often carries the person's name ("Ana's
    // MacBook"); Sentry would otherwise fill it in from the OS.
    event.server_name = None;

    let home = core::home_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();

    // `tracing` fields land in `extra`: scrub every string (paths in particular).
    for value in event.extra.values_mut() {
        scrub_value(value, &home);
    }

    if let Some(message) = event.message.as_mut() {
        *message = core::scrub_text(message, &home);
    }
    if let Some(logentry) = event.logentry.as_mut() {
        logentry.message = core::scrub_text(&logentry.message, &home);
        for param in &mut logentry.params {
            scrub_value(param, &home);
        }
    }

    // Exception values and their stack frames.
    for exception in &mut event.exception.values {
        if let Some(value) = exception.value.as_mut() {
            *value = core::scrub_text(value, &home);
        }
        if let Some(stacktrace) = exception.stacktrace.as_mut() {
            scrub_stacktrace(stacktrace, &home);
        }
    }
    if let Some(stacktrace) = event.stacktrace.as_mut() {
        scrub_stacktrace(stacktrace, &home);
    }

    // Breadcrumbs: drop the sensitive modules, scrub the rest, cap at 50.
    event
        .breadcrumbs
        .values
        .retain(|breadcrumb| !is_sensitive_breadcrumb(breadcrumb));
    for breadcrumb in &mut event.breadcrumbs.values {
        if let Some(message) = breadcrumb.message.as_mut() {
            *message = core::scrub_text(message, &home);
        }
        if let Some(category) = breadcrumb.category.as_mut() {
            *category = core::scrub_text(category, &home);
        }
        for value in breadcrumb.data.values_mut() {
            scrub_value(value, &home);
        }
    }
    event.breadcrumbs.values.truncate(50);

    event
}

fn scrub_stacktrace(stacktrace: &mut sentry::protocol::Stacktrace, home: &str) {
    for frame in &mut stacktrace.frames {
        if let Some(path) = frame.abs_path.as_mut() {
            *path = core::scrub_text(path, home);
        }
        if let Some(path) = frame.filename.as_mut() {
            *path = core::scrub_text(path, home);
        }
    }
}

fn scrub_value(value: &mut Value, home: &str) {
    match value {
        Value::String(text) => *text = core::scrub_text(text, home),
        Value::Array(items) => items.iter_mut().for_each(|item| scrub_value(item, home)),
        Value::Object(map) => map.values_mut().for_each(|item| scrub_value(item, home)),
        _ => {}
    }
}

/// Breadcrumbs from modules that see meeting content, the overlay, screenshots
/// or project/workspace paths are dropped entirely (C11 §1).
fn is_sensitive_breadcrumb(breadcrumb: &sentry::protocol::Breadcrumb) -> bool {
    let mut haystack = String::new();
    if let Some(category) = breadcrumb.category.as_deref() {
        haystack.push_str(category);
    }
    if let Some(message) = breadcrumb.message.as_deref() {
        haystack.push(' ');
        haystack.push_str(message);
    }
    for (key, value) in &breadcrumb.data {
        haystack.push(' ');
        haystack.push_str(key);
        if let Some(text) = value.as_str() {
            haystack.push(' ');
            haystack.push_str(text);
        }
    }
    let haystack = haystack.to_ascii_lowercase();
    [
        "meeting",
        "overlay",
        "screenshot",
        "project",
        "workspace",
        "capture",
        "transcript",
        "answer",
    ]
    .iter()
    .any(|needle| haystack.contains(needle))
}

// ── PostHog (usage analytics) ──────────────────────────────────────────────

/// On-disk telemetry state: the anonymous id and the last-seen version.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    anon_id: Option<String>,
    #[serde(default)]
    last_version: Option<String>,
}

fn state_path() -> Option<PathBuf> {
    foxai_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join("telemetry.json"))
}

/// The onboarding steps of C11 §9.2, each sent at most once per install.
pub const ONBOARDING_SIGNED_IN: &str = "signed_in";
/// The macOS Screen Recording permission was seen granted.
pub const ONBOARDING_PERMISSIONS_GRANTED: &str = "permissions_granted";
/// The first meeting started.
pub const ONBOARDING_FIRST_MEETING: &str = "first_meeting";

/// Path of the onboarding state: a small JSON file in the app data directory,
/// next to `telemetry.json` — never in `config.toml` or the credentials file.
fn onboarding_path() -> Option<PathBuf> {
    foxai_core::paths::data_dir()
        .ok()
        .map(|dir| dir.join("onboarding.json"))
}

/// The on-disk onboarding state: the steps already sent for this install.
#[derive(Debug, Default, Serialize, Deserialize)]
struct OnboardingState {
    #[serde(default)]
    steps: Vec<String>,
}

/// Remembers which onboarding steps this install already sent (C11 §9.2).
///
/// A step is written to the state file when it is first sent; a second process
/// (the next app run) reads it back and stays quiet. Without a resolvable data
/// directory the store still dedupes, in memory only.
#[derive(Debug)]
pub struct OnboardingStore {
    path: Option<PathBuf>,
    /// Steps already sent this run, so the file is read at most once per step.
    sent: Mutex<BTreeSet<String>>,
}

impl OnboardingStore {
    /// A store writing to `path` (in memory only when `None`).
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            sent: Mutex::new(BTreeSet::new()),
        }
    }

    fn load(&self) -> OnboardingState {
        self.path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self, state: &OnboardingState) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        if let Some(parent) = path.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return;
        }
        if let Ok(text) = serde_json::to_string(state) {
            let _ = std::fs::write(path, text);
        }
    }

    /// Record `step`. True only the first time this install sends it.
    pub fn mark_once(&self, step: &str) -> bool {
        let mut sent = self.sent.lock().expect("onboarding mutex is not poisoned");
        if sent.contains(step) {
            return false;
        }
        let mut state = self.load();
        if state.steps.iter().any(|done| done == step) {
            sent.insert(step.to_owned());
            return false;
        }
        state.steps.push(step.to_owned());
        self.save(&state);
        sent.insert(step.to_owned());
        true
    }
}

/// The PostHog client. Cheap when telemetry is off: `capture` is a no-op.
pub struct Telemetry {
    key: String,
    host: String,
    client: reqwest::Client,
    /// Local switch + key + dev gate (not the per-token `ua` claim).
    enabled: AtomicBool,
    /// The current token's `ua` claim (`true` when absent).
    ua_ok: AtomicBool,
    queue: Mutex<Vec<Value>>,
    distinct: Mutex<String>,
    anon_id: String,
    env: &'static str,
    /// Surfaces whose upgrade prompt was already reported in this app run
    /// (C11 §9.2: once per surface per run).
    shown_prompts: Mutex<BTreeSet<String>>,
    /// The steps already sent for this install.
    onboarding: OnboardingStore,
}

impl Telemetry {
    fn load(config: &Config) -> Self {
        let persisted = state_path().and_then(|path| {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Persisted>(&text).ok())
        });
        let mut persisted = persisted.unwrap_or_default();
        if persisted.anon_id.is_none() {
            persisted.anon_id = Some(uuid::Uuid::new_v4().to_string());
            save_state(&persisted);
        }
        let anon_id = persisted.anon_id.clone().unwrap_or_default();

        Self::build(config, anon_id)
    }

    fn build(config: &Config, anon_id: String) -> Self {
        let key = core::posthog_api_key().unwrap_or_default().to_owned();
        let gates = core::Gates::from_env();
        let enabled =
            core::analytics_enabled_with(Some(&key), config.telemetry.usage_analytics, true, gates);
        Self {
            key,
            host: core::posthog_host().trim_end_matches('/').to_owned(),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
            enabled: AtomicBool::new(enabled),
            ua_ok: AtomicBool::new(true),
            queue: Mutex::new(Vec::new()),
            distinct: Mutex::new(anon_id.clone()),
            anon_id,
            env: core::environment(),
            shown_prompts: Mutex::new(BTreeSet::new()),
            onboarding: OnboardingStore::new(onboarding_path()),
        }
    }

    #[cfg(test)]
    fn for_test(anon_id: &str) -> Self {
        Self::for_test_with(anon_id, OnboardingStore::new(None))
    }

    #[cfg(test)]
    fn for_test_with(anon_id: &str, onboarding: OnboardingStore) -> Self {
        Self {
            key: "test-key".to_owned(),
            host: core::DEFAULT_POSTHOG_HOST.to_owned(),
            client: reqwest::Client::new(),
            enabled: AtomicBool::new(true),
            ua_ok: AtomicBool::new(true),
            queue: Mutex::new(Vec::new()),
            distinct: Mutex::new(anon_id.to_owned()),
            anon_id: anon_id.to_owned(),
            env: "development",
            shown_prompts: Mutex::new(BTreeSet::new()),
            onboarding,
        }
    }

    /// Replace the local `usage_analytics` switch. Turning it off sends
    /// `telemetry_opted_out` once and drops the queue (C11 §3).
    pub fn set_usage_analytics(&self, on: bool) {
        if on {
            let gates = core::Gates::from_env();
            if !self.key.is_empty() && !gates.opted_out && gates.dev_ok() {
                self.enabled.store(true, Ordering::Release);
            }
        } else {
            self.opt_out();
        }
    }

    /// Set the token's `ua` claim (`false` suppresses analytics).
    pub fn set_ua_ok(&self, ua_ok: bool) {
        self.ua_ok.store(ua_ok, Ordering::Release);
    }

    /// The current distinct id (account UUID after sign-in, else the anon id).
    pub fn distinct_id(&self) -> String {
        self.distinct
            .lock()
            .expect("distinct mutex is not poisoned")
            .clone()
    }

    /// Switch to the account id and send one `$identify` (C11 §2).
    pub fn identify(&self, account_id: &str) {
        if !self.enabled.load(Ordering::Acquire) || !self.ua_ok.load(Ordering::Acquire) {
            return;
        }
        {
            let mut distinct = self
                .distinct
                .lock()
                .expect("distinct mutex is not poisoned");
            if *distinct == account_id {
                return;
            }
            *distinct = account_id.to_owned();
        }
        let event = json!({
            "event": "$identify",
            "distinct_id": account_id,
            "properties": {
                "$anon_distinct_id": self.anon_id,
                "$set": { "app_version": APP_VERSION, "os": platform::os() },
                "app": "desktop",
                "env": self.env,
                "$geoip_disable": true,
            },
            "timestamp": iso8601_now(),
        });
        self.enqueue(event);
    }

    /// Go back to the anonymous id (sign-out).
    pub fn reset_identity(&self) {
        *self
            .distinct
            .lock()
            .expect("distinct mutex is not poisoned") = self.anon_id.clone();
    }

    /// Send `telemetry_opted_out` once, then stop and drop the queue.
    ///
    /// The pending queue is dropped (C11 §3); the single opt-out event is placed
    /// in the queue instead, so both the 30-second flush loop and the on-quit
    /// [`Self::flush_blocking`] send exactly it.
    pub fn opt_out(&self) {
        // A repeat opt-out must not drop a pending `telemetry_opted_out`.
        if !self.enabled.swap(false, Ordering::AcqRel) {
            return;
        }
        self.queue
            .lock()
            .expect("queue mutex is not poisoned")
            .clear();
        if let Some(props) = filter_event("telemetry_opted_out", &[("kind", json!("analytics"))]) {
            let event = self.make_event("telemetry_opted_out", props);
            self.enqueue(event);
        }
    }

    /// Record one catalog event, dropping unknown events and properties.
    pub fn capture(&self, event: &str, props: &[(&str, Value)]) {
        if !self.enabled.load(Ordering::Acquire) || !self.ua_ok.load(Ordering::Acquire) {
            return;
        }
        let Some(props) = filter_event(event, props) else {
            return;
        };
        if !self.first_time(event, &props) {
            return;
        }
        self.enqueue(self.make_event(event, props));
    }

    /// The repeat limit of the two §9.2 events: `upgrade_prompt_shown` once per
    /// surface per run, `onboarding_step` once per install. Everything else may
    /// repeat freely.
    fn first_time(&self, event: &str, props: &BTreeMap<String, Value>) -> bool {
        match event {
            "upgrade_prompt_shown" => {
                let Some(surface) = props.get("surface").and_then(Value::as_str) else {
                    return false;
                };
                self.shown_prompts
                    .lock()
                    .expect("shown-prompt mutex is not poisoned")
                    .insert(surface.to_owned())
            }
            "onboarding_step" => {
                let Some(step) = props.get("step").and_then(Value::as_str) else {
                    return false;
                };
                self.onboarding.mark_once(step)
            }
            _ => true,
        }
    }

    fn make_event(&self, event: &str, props: BTreeMap<String, Value>) -> Value {
        let mut properties = props;
        properties.insert("app".to_owned(), json!("desktop"));
        properties.insert("app_version".to_owned(), json!(APP_VERSION));
        properties.insert("env".to_owned(), json!(self.env));
        properties.insert("$geoip_disable".to_owned(), json!(true));
        properties.insert("os".to_owned(), json!(platform::os()));
        properties.insert("arch".to_owned(), json!(platform::arch()));
        json!({
            "event": event,
            "distinct_id": self.distinct_id(),
            "properties": properties,
            "timestamp": iso8601_now(),
        })
    }

    fn enqueue(&self, event: Value) {
        let mut queue = self.queue.lock().expect("queue mutex is not poisoned");
        if queue.len() >= QUEUE_CAP {
            let overflow = queue.len() + 1 - QUEUE_CAP;
            queue.drain(0..overflow);
        }
        queue.push(event);
    }

    /// Send everything queued now; drops the batch when the network fails.
    pub async fn flush(&self) {
        let batch = {
            let mut queue = self.queue.lock().expect("queue mutex is not poisoned");
            if queue.is_empty() {
                return;
            }
            std::mem::take(&mut *queue)
        };
        self.send(batch).await;
    }

    /// Flush the queue and wait (called on quit). Always flushes, so a pending
    /// `telemetry_opted_out` left after the switch turned off is not lost.
    pub fn flush_blocking(&self) {
        tauri::async_runtime::block_on(self.flush());
    }

    async fn send(&self, batch: Vec<Value>) {
        if self.key.is_empty() || batch.is_empty() {
            return;
        }
        let url = format!("{}/batch/", self.host);
        let body = json!({ "api_key": self.key, "batch": batch });
        if let Err(error) = self.client.post(&url).json(&body).send().await {
            tracing::debug!(error = %error, "PostHog batch dropped (offline?)");
        }
    }
}

/// Keep only catalog events with catalog properties.
///
/// Returns `None` for an event outside the catalog; unknown properties are
/// dropped (a warning in dev, silent in release). An enum-valued property with
/// a value outside its enum — or missing altogether — drops the whole event
/// (C11 §9.2).
pub fn filter_event(event: &str, props: &[(&str, Value)]) -> Option<BTreeMap<String, Value>> {
    let allowed = core::catalog_props(event)?;
    let mut out = BTreeMap::new();
    for (key, value) in props {
        if allowed.contains(key) {
            out.insert((*key).to_owned(), value.clone());
        } else if cfg!(debug_assertions) {
            tracing::warn!(
                event,
                property = key,
                "dropping property outside the C11 catalog"
            );
        }
    }
    for (property, values) in core::enum_properties(event) {
        let value = out.get(property).and_then(Value::as_str);
        if !value.is_some_and(|value| values.contains(&value)) {
            if cfg!(debug_assertions) {
                tracing::warn!(
                    event,
                    property,
                    "dropping an event with a value outside the C11 enum"
                );
            }
            return None;
        }
    }
    Some(out)
}

fn save_state(state: &Persisted) {
    let Some(path) = state_path() else { return };
    if let Some(parent) = path.parent()
        && std::fs::create_dir_all(parent).is_err()
    {
        return;
    }
    if let Ok(text) = serde_json::to_string(state) {
        let _ = std::fs::write(&path, text);
    }
}

/// Build the client and remember it globally.
pub fn init(config: &Config) -> Arc<Telemetry> {
    let telemetry = Arc::new(Telemetry::load(config));
    let _ = TELEMETRY.set(Arc::clone(&telemetry));
    telemetry
}

/// Spawn the 30-second flush loop.
pub fn start_flush_loop(telemetry: Arc<Telemetry>) {
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(FLUSH_INTERVAL);
        ticker.tick().await; // the first tick fires immediately
        loop {
            ticker.tick().await;
            telemetry.flush().await;
        }
    });
}

/// Emit the launch events: `app_launched` and `update_installed` when the
/// stored version differs from this build.
pub fn emit_launch_events(telemetry: &Telemetry) {
    let path = state_path();
    let mut persisted = path
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Persisted>(&text).ok())
        .unwrap_or_default();

    let first_run = persisted.last_version.is_none();
    if let Some(previous) = persisted.last_version.clone()
        && previous != APP_VERSION
    {
        telemetry.capture(
            "update_installed",
            &[
                ("from_version", json!(previous)),
                ("to_version", json!(APP_VERSION)),
            ],
        );
    }
    telemetry.capture(
        "app_launched",
        &[
            ("os", json!(platform::os())),
            ("arch", json!(platform::arch())),
            ("first_run", json!(first_run)),
        ],
    );

    if persisted.last_version.as_deref() != Some(APP_VERSION) {
        persisted.last_version = Some(APP_VERSION.to_owned());
        save_state(&persisted);
    }
}

/// Record a catalog event from Rust code (no-op when telemetry is off).
pub fn track(event: &str, props: &[(&str, Value)]) {
    if let Some(telemetry) = get() {
        telemetry.capture(event, props);
    }
}

/// Record a catalog event coming from the UI as a JSON object.
pub fn track_value(event: &str, props: Option<Value>) {
    let Some(telemetry) = get() else { return };
    let map = props
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let pairs: Vec<(&str, Value)> = map
        .iter()
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    telemetry.capture(event, &pairs);
}

/// Record one onboarding step (C11 §9.2), sent at most once per install.
pub fn track_onboarding_step(step: &str) {
    track("onboarding_step", &[("step", json!(step))]);
}

/// Record `permissions_granted` the first time the macOS Screen Recording
/// permission is seen granted (C11 §9.2).
///
/// macOS only: elsewhere there is no capture permission to grant, so the step
/// would not say anything about the user.
pub fn note_screen_permission(screen: foxai_capture::permissions::Permission) {
    if cfg!(target_os = "macos") && screen == foxai_capture::permissions::Permission::Granted {
        track_onboarding_step(ONBOARDING_PERMISSIONS_GRANTED);
    }
}

/// Apply a token's identity to Sentry and PostHog (`None` on sign-out).
pub fn sync_identity(access_token: Option<&str>) {
    let Some(telemetry) = get() else { return };
    match access_token {
        Some(token) => {
            if let Some(sub) = core::token_sub(token) {
                telemetry.identify(&sub);
                sentry_set_user(Some(&sub));
            }
            telemetry.set_ua_ok(core::token_ua_claim(token).unwrap_or(true));
        }
        None => {
            telemetry.reset_identity();
            telemetry.set_ua_ok(true);
            sentry_set_user(None);
        }
    }
}

/// The event batch sent to PostHog, exposed for the `telemetry_config` command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryConfig {
    /// Whether the webview should initialize `@sentry/browser`.
    pub sentry_enabled: bool,
    /// The Sentry DSN to use (public write key), when enabled.
    pub sentry_dsn: Option<String>,
    /// Sentry release name.
    pub release: String,
    /// `production` or `development`.
    pub environment: String,
    /// Whether usage analytics are currently on (the UI never talks to PostHog).
    pub analytics_enabled: bool,
    /// The user's home directory, so the webview can scrub it from events.
    pub home: Option<String>,
}

/// Whether the app is currently allowed to send analytics (local switch, key
/// and the token's `ua` claim). Sent to fox-realtime as `hello.analytics`.
pub fn analytics_enabled() -> bool {
    get()
        .map(|telemetry| {
            telemetry.enabled.load(Ordering::Acquire) && telemetry.ua_ok.load(Ordering::Acquire)
        })
        .unwrap_or(false)
}

/// The webview's Sentry configuration and current switches.
pub fn telemetry_config() -> TelemetryConfig {
    let analytics_enabled = get()
        .map(|telemetry| telemetry.enabled.load(Ordering::Acquire))
        .unwrap_or(false);
    TelemetryConfig {
        sentry_enabled: sentry_enabled() && CRASH_REPORTS.load(Ordering::Acquire),
        sentry_dsn: core::sentry_dsn().map(str::to_owned),
        release: format!("foxai-app@{APP_VERSION}"),
        environment: core::environment().to_owned(),
        analytics_enabled,
        home: core::home_dir().map(|dir| dir.to_string_lossy().into_owned()),
    }
}

/// Format the current time as an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
fn iso8601_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days since 1970-01-01 → (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_filter_drops_unknown_events_and_properties() {
        let filtered = filter_event(
            "meeting_started",
            &[
                ("meeting_type", json!("quick")),
                ("mode", json!("notes")),
                ("title", json!("Board review — secret")),
            ],
        )
        .expect("catalog event");
        assert_eq!(filtered.get("meeting_type"), Some(&json!("quick")));
        assert_eq!(filtered.get("mode"), Some(&json!("notes")));
        assert!(!filtered.contains_key("title"));

        assert!(filter_event("meeting_titled", &[]).is_none());
        let signed_in = filter_event("signed_in", &[("email", json!("a@b.c"))]).expect("event");
        assert!(signed_in.is_empty());
    }

    #[test]
    fn catalog_accepts_project_tree_opened() {
        // The Code tab emits this event; it carries no properties.
        let filtered = filter_event("project_tree_opened", &[]).expect("catalog event");
        assert!(filtered.is_empty());
        let with_content = filter_event("project_tree_opened", &[("path", json!("/tmp/x"))])
            .expect("catalog event");
        assert!(with_content.is_empty());
    }

    #[test]
    fn catalog_accepts_the_upgrade_and_onboarding_events() {
        let clicked = filter_event(
            "upgrade_clicked",
            &[("surface", json!("credits_card")), ("title", json!("Buy"))],
        )
        .expect("catalog event");
        assert_eq!(clicked.get("surface"), Some(&json!("credits_card")));
        assert!(!clicked.contains_key("title"));

        let shown = filter_event("upgrade_prompt_shown", &[("surface", json!("settings"))])
            .expect("catalog event");
        assert_eq!(shown.get("surface"), Some(&json!("settings")));

        let step = filter_event("onboarding_step", &[("step", json!("first_meeting"))])
            .expect("catalog event");
        assert_eq!(step.get("step"), Some(&json!("first_meeting")));
    }

    #[test]
    fn catalog_drops_values_outside_an_enum() {
        // Website-only surfaces are not app surfaces.
        assert!(filter_event("upgrade_clicked", &[("surface", json!("pricing"))]).is_none());
        assert!(
            filter_event(
                "upgrade_prompt_shown",
                &[("surface", json!("dashboard_banner"))]
            )
            .is_none()
        );
        // A value that is not a string, and free text, are refused.
        assert!(filter_event("onboarding_step", &[("step", json!(3))]).is_none());
        assert!(filter_event("onboarding_step", &[("step", json!("signed in"))]).is_none());
        // The enum property is required: without it the event means nothing.
        assert!(filter_event("upgrade_prompt_shown", &[]).is_none());
        assert!(filter_event("upgrade_clicked", &[]).is_none());
        assert!(filter_event("onboarding_step", &[]).is_none());
    }

    #[test]
    fn upgrade_prompt_shown_is_once_per_surface_per_run() {
        let telemetry = Telemetry::for_test("anon");
        for _ in 0..3 {
            telemetry.capture("upgrade_prompt_shown", &[("surface", json!("settings"))]);
        }
        telemetry.capture(
            "upgrade_prompt_shown",
            &[("surface", json!("credits_card"))],
        );
        telemetry.capture(
            "upgrade_prompt_shown",
            &[("surface", json!("credits_card"))],
        );
        // A click is reported every time.
        telemetry.capture("upgrade_clicked", &[("surface", json!("settings"))]);
        telemetry.capture("upgrade_clicked", &[("surface", json!("settings"))]);
        let queue = telemetry.queue.lock().unwrap();
        let names: Vec<&str> = queue
            .iter()
            .map(|event| event["event"].as_str().expect("event name"))
            .collect();
        assert_eq!(
            names,
            [
                "upgrade_prompt_shown",
                "upgrade_prompt_shown",
                "upgrade_clicked",
                "upgrade_clicked",
            ]
        );
        assert_eq!(queue[0]["properties"]["surface"], json!("settings"));
        assert_eq!(queue[1]["properties"]["surface"], json!("credits_card"));
    }

    #[test]
    fn onboarding_steps_are_remembered_in_the_state_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("onboarding.json");
        let store = OnboardingStore::new(Some(path.clone()));
        assert!(store.mark_once(ONBOARDING_SIGNED_IN));
        assert!(!store.mark_once(ONBOARDING_SIGNED_IN));
        assert!(store.mark_once(ONBOARDING_FIRST_MEETING));
        assert!(!store.mark_once(ONBOARDING_FIRST_MEETING));

        // The next app run reads the file and remembers both steps.
        let next_run = OnboardingStore::new(Some(path.clone()));
        assert!(!next_run.mark_once(ONBOARDING_SIGNED_IN));
        assert!(!next_run.mark_once(ONBOARDING_FIRST_MEETING));
        assert!(next_run.mark_once(ONBOARDING_PERMISSIONS_GRANTED));
    }

    #[test]
    fn onboarding_step_is_sent_once_per_install() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("onboarding.json");
        let telemetry = Telemetry::for_test_with("anon", OnboardingStore::new(Some(path.clone())));
        telemetry.capture("onboarding_step", &[("step", json!("permissions_granted"))]);
        telemetry.capture("onboarding_step", &[("step", json!("permissions_granted"))]);
        assert_eq!(telemetry.queue.lock().unwrap().len(), 1);

        // A later run with the same data directory stays quiet.
        let next_run = Telemetry::for_test_with("anon", OnboardingStore::new(Some(path)));
        next_run.capture("onboarding_step", &[("step", json!("permissions_granted"))]);
        assert!(next_run.queue.lock().unwrap().is_empty());
    }

    #[test]
    fn a_step_outside_the_enum_is_not_remembered() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("onboarding.json");
        let telemetry = Telemetry::for_test_with("anon", OnboardingStore::new(Some(path.clone())));
        telemetry.capture("onboarding_step", &[("step", json!("signed-in"))]);
        assert!(telemetry.queue.lock().unwrap().is_empty());
        // Nothing was recorded, so the real step still goes out.
        assert!(OnboardingStore::new(Some(path)).mark_once(ONBOARDING_SIGNED_IN));
    }

    #[test]
    fn an_onboarding_store_without_a_path_still_dedupes_in_memory() {
        let store = OnboardingStore::new(None);
        assert!(store.mark_once(ONBOARDING_SIGNED_IN));
        assert!(!store.mark_once(ONBOARDING_SIGNED_IN));
    }

    #[test]
    fn empty_queue_cap_keeps_the_newest() {
        let telemetry = Telemetry::for_test("anon");
        for index in 0..(QUEUE_CAP + 75) {
            telemetry.capture("setting_changed", &[("setting", json!(index))]);
        }
        let queue = telemetry.queue.lock().unwrap();
        assert_eq!(queue.len(), QUEUE_CAP);
        // The oldest 75 were dropped; the first kept event is the 75th.
        assert_eq!(queue[0]["properties"]["setting"], json!(75));
    }

    #[test]
    fn ua_false_suppresses_analytics() {
        let telemetry = Telemetry::for_test("anon");
        telemetry.set_ua_ok(false);
        telemetry.capture(
            "setting_changed",
            &[("setting", json!("voice.answer_style"))],
        );
        assert!(telemetry.queue.lock().unwrap().is_empty());
    }

    #[test]
    fn switching_off_stops_immediately_and_sends_one_opt_out() {
        let telemetry = Telemetry::for_test("anon");
        telemetry.capture("setting_changed", &[("setting", json!("ui.theme"))]);
        assert_eq!(telemetry.queue.lock().unwrap().len(), 1);
        telemetry.set_usage_analytics(false);
        {
            let queue = telemetry.queue.lock().unwrap();
            // The pending event was dropped; exactly one opt-out remains.
            assert_eq!(queue.len(), 1);
            assert_eq!(queue[0]["event"], json!("telemetry_opted_out"));
            assert_eq!(queue[0]["properties"]["kind"], json!("analytics"));
        }
        telemetry.capture("setting_changed", &[("setting", json!("ui.theme"))]);
        // The later event was dropped (the switch is off).
        assert_eq!(telemetry.queue.lock().unwrap().len(), 1);
        // A second opt-out is a no-op.
        telemetry.opt_out();
        assert_eq!(telemetry.queue.lock().unwrap().len(), 1);
    }

    #[test]
    fn opt_out_before_anything_queued_still_reports_once() {
        let telemetry = Telemetry::for_test("anon");
        telemetry.opt_out();
        let queue = telemetry.queue.lock().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0]["event"], json!("telemetry_opted_out"));
    }

    #[test]
    fn identify_replaces_the_anonymous_id() {
        let telemetry = Telemetry::for_test("anon-1");
        telemetry.identify("user-1");
        assert_eq!(telemetry.distinct_id(), "user-1");
        let queue = telemetry.queue.lock().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0]["event"], json!("$identify"));
        assert_eq!(queue[0]["properties"]["$anon_distinct_id"], json!("anon-1"));
    }

    #[test]
    fn event_batch_carries_the_contract_base_properties() {
        let telemetry = Telemetry::for_test("anon-2");
        telemetry.capture("app_launched", &[("first_run", json!(true))]);
        let queue = telemetry.queue.lock().unwrap();
        let props = &queue[0]["properties"];
        assert_eq!(props["app"], json!("desktop"));
        assert_eq!(props["$geoip_disable"], json!(true));
        assert_eq!(props["app_version"], json!(APP_VERSION));
        assert_eq!(props["first_run"], json!(true));
    }

    #[test]
    fn iso8601_has_the_expected_shape() {
        let stamp = iso8601_now();
        assert_eq!(stamp.len(), 20, "{stamp}");
        assert!(stamp.ends_with('Z'), "{stamp}");
        assert_eq!(&stamp[4..5], "-");
        assert_eq!(&stamp[10..11], "T");
    }

    #[test]
    fn event_scrubbing_reduces_paths_but_keeps_source_frames() {
        let mut event = sentry::protocol::Event {
            message: Some("failed to read /opt/secret/customer/project.txt".to_owned()),
            ..Default::default()
        };
        event.exception.values.push(sentry::protocol::Exception {
            value: Some("could not open /mnt/share/acme/report.pdf".to_owned()),
            ..Default::default()
        });
        let mut breadcrumb = sentry::protocol::Breadcrumb {
            message: Some("wrote /opt/secret/customer/out.csv".to_owned()),
            ..Default::default()
        };
        breadcrumb
            .data
            .insert("path".to_owned(), json!("/opt/secret/customer/out.csv"));
        event.breadcrumbs.values.push(breadcrumb);
        event.server_name = Some("Anas-MacBook-Pro.local".into());

        let scrubbed = scrub_event(event);
        assert!(scrubbed.server_name.is_none(), "the host name is dropped");
        assert_eq!(scrubbed.message.as_deref(), Some("failed to read <path>"));
        assert_eq!(
            scrubbed.exception.values[0].value.as_deref(),
            Some("could not open <path>")
        );
        assert_eq!(
            scrubbed.breadcrumbs.values[0].message.as_deref(),
            Some("wrote <path>")
        );
        assert_eq!(scrubbed.breadcrumbs.values[0].data["path"], json!("<path>"));
        // Never attach a request body or local variables.
        assert!(scrubbed.request.is_none());
    }

    #[test]
    fn source_frame_paths_keep_the_home_scrubbed_form() {
        let frame = sentry::protocol::Frame {
            abs_path: Some(
                "/opt/build/.cargo/registry/src/index.crates.io-1/serde-1.0.0/src/lib.rs"
                    .to_owned(),
            ),
            ..Default::default()
        };
        let event = sentry::protocol::Event {
            stacktrace: Some(sentry::protocol::Stacktrace {
                frames: vec![frame],
                ..Default::default()
            }),
            ..Default::default()
        };
        let scrubbed = scrub_event(event);
        assert_eq!(
            scrubbed.stacktrace.expect("stacktrace").frames[0]
                .abs_path
                .as_deref(),
            Some("/opt/build/.cargo/registry/src/index.crates.io-1/serde-1.0.0/src/lib.rs")
        );
    }

    #[test]
    fn sensitive_breadcrumbs_are_dropped() {
        let mut breadcrumb = sentry::protocol::Breadcrumb {
            category: Some("foxai_app::session".to_owned()),
            message: Some("meeting started".to_owned()),
            ..Default::default()
        };
        assert!(is_sensitive_breadcrumb(&breadcrumb));
        breadcrumb.category = Some("foxai_core::api".to_owned());
        breadcrumb.message = Some("GET /api/me".to_owned());
        assert!(!is_sensitive_breadcrumb(&breadcrumb));
    }
}
