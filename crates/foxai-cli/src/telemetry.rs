//! Crash reporting for the CLI (contract C11).
//!
//! The few `error!`/`warn!` lines the CLI emits become Sentry events and
//! breadcrumbs. Usage analytics are desktop-only. The same environment gates
//! as the app apply: no DSN, `DO_NOT_TRACK=1`/`FOXAI_NO_TELEMETRY=1`, a debug
//! build without `FOXAI_TELEMETRY_DEV=1`, or `[telemetry] crash_reports =
//! false` all turn it off.

use std::sync::atomic::{AtomicBool, Ordering};

use foxai_core::config::Config;
use foxai_core::telemetry as core;
use serde_json::Value;

static SENTRY_ENABLED: AtomicBool = AtomicBool::new(false);

/// Whether a Sentry client is installed.
pub fn sentry_enabled() -> bool {
    SENTRY_ENABLED.load(Ordering::Acquire)
}

/// Initialize Sentry for `foxai-cli`. The guard must stay alive until the
/// process exits.
pub fn init_sentry(config: &Config) -> Option<sentry::ClientInitGuard> {
    let dsn = core::sentry_dsn()?;
    let gates = core::Gates::from_env();
    if !core::crash_reports_enabled_with(Some(dsn), config.telemetry.crash_reports, gates) {
        return None;
    }

    let options = sentry::ClientOptions::new()
        .release(format!("foxai-cli@{}", foxai_core::VERSION))
        .environment(core::environment())
        .send_default_pii(false)
        .attach_stacktrace(true)
        .traces_sample_rate(0.0)
        .before_send(|event| Some(scrub_event(event)));

    let guard = sentry::init((dsn, options));
    SENTRY_ENABLED.store(true, Ordering::Release);
    Some(guard)
}

fn scrub_event(mut event: sentry::protocol::Event<'static>) -> sentry::protocol::Event<'static> {
    event.request = None;
    event.tags.clear();
    let home = core::home_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    for value in event.extra.values_mut() {
        scrub_value(value, &home);
    }
    if let Some(message) = event.message.as_mut() {
        *message = core::scrub_text(message, &home);
    }
    if let Some(logentry) = event.logentry.as_mut() {
        logentry.message = core::scrub_text(&logentry.message, &home);
    }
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

fn is_sensitive_breadcrumb(breadcrumb: &sentry::protocol::Breadcrumb) -> bool {
    let mut haystack = String::new();
    if let Some(category) = breadcrumb.category.as_deref() {
        haystack.push_str(category);
    }
    if let Some(message) = breadcrumb.message.as_deref() {
        haystack.push(' ');
        haystack.push_str(message);
    }
    let haystack = haystack.to_ascii_lowercase();
    [
        "meeting",
        "overlay",
        "screenshot",
        "project",
        "workspace",
        "capture",
    ]
    .iter()
    .any(|needle| haystack.contains(needle))
}
