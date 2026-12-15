//! Telemetry decisions shared by the desktop app and the CLI (contract C11).
//!
//! This module is pure: it holds the build-time keys, the environment gates,
//! the event catalog, the bucket helpers and the home-path scrubber. It has no
//! network or Sentry/PostHog types, so both binaries can share one source of
//! truth and the rules stay unit-testable without touching the network.
//!
//! See `contracts/C11-telemetry.md`.

use std::path::PathBuf;

/// Build-time Sentry DSN (`FOXAI_SENTRY_DSN`). Empty or missing disables crash
/// reports.
pub const SENTRY_DSN: Option<&str> = option_env!("FOXAI_SENTRY_DSN");
/// Build-time PostHog project API key (`FOXAI_POSTHOG_API_KEY`). Empty or
/// missing disables usage analytics.
pub const POSTHOG_API_KEY: Option<&str> = option_env!("FOXAI_POSTHOG_API_KEY");
/// Build-time PostHog host (`FOXAI_POSTHOG_HOST`).
pub const POSTHOG_HOST: Option<&str> = option_env!("FOXAI_POSTHOG_HOST");
/// Default PostHog host when `FOXAI_POSTHOG_HOST` is not set at build time.
pub const DEFAULT_POSTHOG_HOST: &str = "https://us.i.posthog.com";

/// Trim and drop an empty build-time value.
fn non_empty(value: Option<&'static str>) -> Option<&'static str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The Sentry DSN, or `None` when the build has none.
pub fn sentry_dsn() -> Option<&'static str> {
    non_empty(SENTRY_DSN)
}

/// The PostHog API key, or `None` when the build has none.
pub fn posthog_api_key() -> Option<&'static str> {
    non_empty(POSTHOG_API_KEY)
}

/// The PostHog host, defaulting to [`DEFAULT_POSTHOG_HOST`].
pub fn posthog_host() -> &'static str {
    non_empty(POSTHOG_HOST).unwrap_or(DEFAULT_POSTHOG_HOST)
}

/// `FOXAI_TELEMETRY_DEV=1` lets a debug build send telemetry (C11 §5).
pub const TELEMETRY_DEV_ENV: &str = "FOXAI_TELEMETRY_DEV";

/// Environment variable that, set to `1`, turns all telemetry off.
pub const DO_NOT_TRACK_ENV: &str = "DO_NOT_TRACK";
/// Second opt-out variable, for users who do not set `DO_NOT_TRACK`.
pub const NO_TELEMETRY_ENV: &str = "FOXAI_NO_TELEMETRY";

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| value == "1")
        .unwrap_or(false)
}

/// Whether any opt-out variable is set, using `read` for the environment.
///
/// Injected so the rule can be tested without mutating the process
/// environment.
pub fn opted_out_with(read: impl Fn(&str) -> bool) -> bool {
    read(DO_NOT_TRACK_ENV) || read(NO_TELEMETRY_ENV)
}

/// Whether `DO_NOT_TRACK=1` or `FOXAI_NO_TELEMETRY=1` disables telemetry.
pub fn opted_out() -> bool {
    opted_out_with(env_flag)
}

/// Whether this is a release build (telemetry may actually send).
pub fn is_release() -> bool {
    !cfg!(debug_assertions)
}

/// The environment gate: a release build, or `FOXAI_TELEMETRY_DEV=1`.
pub fn dev_override() -> bool {
    env_flag(TELEMETRY_DEV_ENV)
}

/// The Sentry/PostHog environment name.
pub fn environment() -> &'static str {
    if is_release() {
        "production"
    } else {
        "development"
    }
}

/// The three environment decisions telemetry depends on, captured once so the
/// rule functions stay pure and testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gates {
    /// `DO_NOT_TRACK=1` or `FOXAI_NO_TELEMETRY=1`.
    pub opted_out: bool,
    /// `FOXAI_TELEMETRY_DEV=1`.
    pub dev_override: bool,
    /// A release build.
    pub release: bool,
}

impl Gates {
    /// Read the gates from the real environment.
    pub fn from_env() -> Self {
        Self {
            opted_out: opted_out(),
            dev_override: dev_override(),
            release: is_release(),
        }
    }

    /// The build is allowed to send telemetry at all.
    pub fn dev_ok(self) -> bool {
        self.release || self.dev_override
    }
}

/// Whether crash reports are on, given a DSN (or not), the local switch and the
/// environment gates.
pub fn crash_reports_enabled_with(key: Option<&str>, settings: bool, gates: Gates) -> bool {
    non_empty_static(key).is_some() && settings && !gates.opted_out && gates.dev_ok()
}

/// Whether usage analytics are on, given a key (or not), the local switch, the
/// token's `ua` claim (`true` when absent) and the environment gates.
pub fn analytics_enabled_with(
    key: Option<&str>,
    settings: bool,
    ua_ok: bool,
    gates: Gates,
) -> bool {
    non_empty_static(key).is_some() && settings && ua_ok && !gates.opted_out && gates.dev_ok()
}

/// Trim and drop an empty value of any lifetime.
fn non_empty_static(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The base properties every event carries (C11 §4).
pub const BASE_PROPERTIES: &[&str] = &["app", "app_version", "env", "$geoip_disable", "os", "arch"];

/// The fox-app desktop event catalog (C11 §4): event name → its property keys.
///
/// Every event also carries [`BASE_PROPERTIES`]. Any event or property outside
/// this table is dropped.
pub const DESKTOP_EVENTS: &[(&str, &[&str])] = &[
    ("app_launched", &["os", "arch", "first_run"]),
    ("signed_in", &[]),
    ("meeting_started", &["meeting_type", "mode"]),
    (
        "meeting_ended",
        &["duration_bucket", "answers_bucket", "screenshots_bucket"],
    ),
    ("answer_shown", &["latency_bucket", "answer_style"]),
    ("shortcut_used", &["shortcut"]),
    ("project_shared", &["confirmed", "files_bucket"]),
    ("project_connected", &["source"]),
    ("coach_note", &["severity", "has_location"]),
    ("coach_screen_capture", &["trigger"]),
    ("manual_capture", &["source"]),
    ("project_tree_opened", &[]),
    ("board_updated", &["ops", "blocks", "boards"]),
    ("update_installed", &["from_version", "to_version"]),
    ("setting_changed", &["setting"]),
    ("telemetry_opted_out", &["kind"]),
    ("upgrade_prompt_shown", &["surface"]),
    ("upgrade_clicked", &["surface"]),
    ("onboarding_step", &["step"]),
];

/// The allowed property keys for a catalog event, or `None` when the event is
/// not in the catalog.
pub fn catalog_props(event: &str) -> Option<&'static [&'static str]> {
    DESKTOP_EVENTS
        .iter()
        .find(|(name, _)| *name == event)
        .map(|(_, props)| *props)
}

/// Enum-valued properties (C11 §9.2): event, property and the only values that
/// may be sent. A value outside the enum (or a missing property) drops the
/// whole event, so free text can never reach PostHog through one of these keys.
pub const DESKTOP_ENUM_PROPERTIES: &[(&str, &str, &[&str])] = &[
    (
        "upgrade_prompt_shown",
        "surface",
        &["credits_card", "settings"],
    ),
    ("upgrade_clicked", "surface", &["credits_card", "settings"]),
    (
        "onboarding_step",
        "step",
        &["signed_in", "permissions_granted", "first_meeting"],
    ),
];

/// The enum-valued properties of `event` and their allowed values.
pub fn enum_properties(
    event: &str,
) -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    DESKTOP_ENUM_PROPERTIES
        .iter()
        .filter(move |(name, _, _)| *name == event)
        .map(|(_, property, values)| (*property, *values))
}

/// Duration bucket (C11 §4): `<1m`, `1-5m`, `5-15m`, `15-30m`, `30-60m`, `60m+`.
pub fn duration_bucket(millis: u64) -> &'static str {
    let minutes = millis / 60_000;
    if minutes < 1 {
        "<1m"
    } else if minutes < 5 {
        "1-5m"
    } else if minutes < 15 {
        "5-15m"
    } else if minutes < 30 {
        "15-30m"
    } else if minutes < 60 {
        "30-60m"
    } else {
        "60m+"
    }
}

/// Latency bucket (C11 §4): `<1s`, `1-2s`, `2-4s`, `4-8s`, `8s+`.
pub fn latency_bucket(millis: u64) -> &'static str {
    if millis < 1_000 {
        "<1s"
    } else if millis < 2_000 {
        "1-2s"
    } else if millis < 4_000 {
        "2-4s"
    } else if millis < 8_000 {
        "4-8s"
    } else {
        "8s+"
    }
}

/// Count bucket (C11 §4): `0`, `1`, `2-5`, `6-20`, `21-100`, `100+`.
pub fn count_bucket(count: u64) -> &'static str {
    match count {
        0 => "0",
        1 => "1",
        2..=5 => "2-5",
        6..=20 => "6-20",
        21..=100 => "21-100",
        _ => "100+",
    }
}

/// The user's home directory, when it can be determined.
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Replace `home` in `text` with `~`. A no-op when `home` is empty.
pub fn scrub_home(text: &str, home: &str) -> String {
    if home.is_empty() {
        return text.to_owned();
    }
    text.replace(home, "~")
}

/// The marker an absolute path is replaced with in error reports (C11 §1: no
/// full file paths, no project or workspace file names).
pub const PATH_MARKER: &str = "<path>";

/// Scrub a free-text value for an error report (C11 §1): the home directory
/// becomes `~`, then any absolute path outside the app's own Rust source
/// frames becomes [`PATH_MARKER`].
pub fn scrub_text(text: &str, home: &str) -> String {
    scrub_absolute_paths(&scrub_home(text, home))
}

/// Replace absolute paths in `text` with [`PATH_MARKER`].
///
/// A Rust source frame path (a `.rs` file under the cargo registry or this
/// repository) is kept, because it names our own code, not user data. Every
/// other absolute path — a shared workspace, a project folder, a résumé file —
/// is removed, including its basename, so no file or folder name can leak.
pub fn scrub_absolute_paths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(end) = path_end_at(bytes, i) {
            let path = &text[i..end];
            if is_rust_source_frame(path) {
                out.push_str(path);
            } else {
                out.push_str(PATH_MARKER);
            }
            i = end;
        } else {
            let ch = text[i..].chars().next().expect("index is a char boundary");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// The end byte of an absolute path starting at `i`, or `None` when no path
/// starts there (or the token is too short to be an absolute path).
fn path_end_at(bytes: &[u8], i: usize) -> Option<usize> {
    let windows = is_windows_path_start(bytes, i);
    let unix = is_unix_path_start(bytes, i);
    if !windows && !unix {
        return None;
    }
    let mut end = i;
    while end < bytes.len() && is_path_char(bytes[end]) {
        end += 1;
    }
    // Trim trailing sentence punctuation that is not part of the path.
    while end > i && matches!(bytes[end - 1], b'.' | b',' | b';' | b':' | b'\'' | b'"') {
        end -= 1;
    }
    let path = &bytes[i..end];
    if unix {
        // At least two `/`-separated segments, e.g. `/a/b`.
        if path.iter().filter(|&&byte| byte == b'/').count() < 2 {
            return None;
        }
    } else if path.len() < 4 {
        // A Windows path needs at least `X:\a`.
        return None;
    }
    Some(end)
}

/// A Unix absolute path starts at `/` or at a scrubbed `~/` home prefix, and
/// only at a token boundary (so `and/or` and `https://host/a/b` are not
/// treated as filesystem paths).
fn is_unix_path_start(bytes: &[u8], i: usize) -> bool {
    let leading = bytes[i] == b'/' || (bytes[i] == b'~' && bytes.get(i + 1) == Some(&b'/'));
    leading && at_boundary(bytes, i)
}

/// A path starts at `i` when it follows a non-path character.
fn at_boundary(bytes: &[u8], i: usize) -> bool {
    i == 0 || !is_path_char(bytes[i - 1])
}

/// `X:\` or `X:/` at a token boundary.
fn is_windows_path_start(bytes: &[u8], i: usize) -> bool {
    i + 2 < bytes.len()
        && bytes[i].is_ascii_alphabetic()
        && bytes[i + 1] == b':'
        && matches!(bytes[i + 2], b'\\' | b'/')
        && at_boundary(bytes, i)
}

/// Characters that can appear inside a path.
fn is_path_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'/' | b'\\' | b'.' | b'-' | b'_' | b'~' | b':' | b'%' | b'+' | b'@' | b'$'
        )
        || byte >= 0x80
}

/// Whether a path is one of our own Rust source frames: a `.rs` file under the
/// cargo registry or this repository.
fn is_rust_source_frame(path: &str) -> bool {
    path.ends_with(".rs")
        && (path.contains(".cargo/registry")
            || path.contains("/registry/src/")
            || path.contains("/fox-app/")
            || path.contains(".cargo\\registry")
            || path.contains("\\registry\\src\\")
            || path.contains("\\fox-app\\"))
}

/// Decode a JWT-style access token's payload into JSON (no signature check).
pub fn decode_access_token(token: &str) -> Option<serde_json::Value> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The token's `sub` claim (the account UUID), when present.
pub fn token_sub(token: &str) -> Option<String> {
    decode_access_token(token)?
        .get("sub")?
        .as_str()
        .map(str::to_owned)
}

/// The token's `ua` claim (C1). `None` means the claim is absent (treated as
/// `true`, the default) or the token is not decodable.
pub fn token_ua_claim(token: &str) -> Option<bool> {
    decode_access_token(token)?.get("ua")?.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gates() -> Gates {
        Gates {
            opted_out: false,
            dev_override: false,
            release: true,
        }
    }

    #[test]
    fn telemetry_is_off_without_keys() {
        assert!(!crash_reports_enabled_with(None, true, gates()));
        assert!(!crash_reports_enabled_with(Some(""), true, gates()));
        assert!(!crash_reports_enabled_with(Some("   "), true, gates()));
        assert!(!analytics_enabled_with(None, true, true, gates()));
        assert!(!analytics_enabled_with(Some(""), true, true, gates()));
    }

    #[test]
    fn telemetry_is_on_with_a_key_and_off_with_a_switch() {
        assert!(crash_reports_enabled_with(Some("dsn"), true, gates()));
        assert!(!crash_reports_enabled_with(Some("dsn"), false, gates()));
        assert!(analytics_enabled_with(Some("key"), true, true, gates()));
        assert!(!analytics_enabled_with(Some("key"), false, true, gates()));
    }

    #[test]
    fn opt_out_env_turns_everything_off() {
        let off = Gates {
            opted_out: true,
            ..gates()
        };
        assert!(!crash_reports_enabled_with(Some("dsn"), true, off));
        assert!(!analytics_enabled_with(Some("key"), true, true, off));
    }

    #[test]
    fn do_not_track_is_recognised() {
        assert!(opted_out_with(|name| name == DO_NOT_TRACK_ENV));
        assert!(opted_out_with(|name| name == NO_TELEMETRY_ENV));
        assert!(!opted_out_with(|_| false));
    }

    #[test]
    fn debug_builds_need_the_dev_override() {
        let debug = Gates {
            release: false,
            dev_override: false,
            opted_out: false,
        };
        assert!(!crash_reports_enabled_with(Some("dsn"), true, debug));
        assert!(!analytics_enabled_with(Some("key"), true, true, debug));
        let dev = Gates {
            dev_override: true,
            ..debug
        };
        assert!(crash_reports_enabled_with(Some("dsn"), true, dev));
        assert!(analytics_enabled_with(Some("key"), true, true, dev));
    }

    #[test]
    fn ua_false_suppresses_analytics() {
        assert!(!analytics_enabled_with(Some("key"), true, false, gates()));
    }

    #[test]
    fn catalog_has_the_desktop_events() {
        assert_eq!(catalog_props("signed_in"), Some(&[][..]));
        assert_eq!(
            catalog_props("meeting_started"),
            Some(&["meeting_type", "mode"][..])
        );
        assert!(catalog_props("answer_shown").is_some());
        assert_eq!(catalog_props("project_connected"), Some(&["source"][..]));
        assert_eq!(
            catalog_props("coach_note"),
            Some(&["severity", "has_location"][..])
        );
        assert_eq!(
            catalog_props("coach_screen_capture"),
            Some(&["trigger"][..])
        );
        assert_eq!(
            catalog_props("board_updated"),
            Some(&["ops", "blocks", "boards"][..])
        );
        assert_eq!(catalog_props("manual_capture"), Some(&["source"][..]));
        assert_eq!(catalog_props("project_tree_opened"), Some(&[][..]));
        assert_eq!(
            catalog_props("upgrade_prompt_shown"),
            Some(&["surface"][..])
        );
        assert_eq!(catalog_props("upgrade_clicked"), Some(&["surface"][..]));
        assert_eq!(catalog_props("onboarding_step"), Some(&["step"][..]));
        assert!(catalog_props("not_an_event").is_none());
    }

    #[test]
    fn enum_properties_match_the_contract() {
        let surfaces = enum_properties("upgrade_clicked").collect::<Vec<_>>();
        assert_eq!(
            surfaces,
            vec![("surface", &["credits_card", "settings"][..])]
        );
        assert_eq!(
            enum_properties("upgrade_prompt_shown").collect::<Vec<_>>(),
            vec![("surface", &["credits_card", "settings"][..])]
        );
        let steps = enum_properties("onboarding_step").collect::<Vec<_>>();
        assert_eq!(
            steps,
            vec![(
                "step",
                &["signed_in", "permissions_granted", "first_meeting"][..]
            )]
        );
        // Every enum-valued property is a catalog property of its event.
        for (event, property, _) in DESKTOP_ENUM_PROPERTIES {
            let props = catalog_props(event).expect("the event is in the catalog");
            assert!(props.contains(property), "{event}.{property}");
        }
        assert_eq!(enum_properties("meeting_started").count(), 0);
    }

    #[test]
    fn buckets_match_the_contract() {
        assert_eq!(duration_bucket(0), "<1m");
        assert_eq!(duration_bucket(60_000), "1-5m");
        assert_eq!(duration_bucket(60 * 60_000), "60m+");
        assert_eq!(latency_bucket(999), "<1s");
        assert_eq!(latency_bucket(1_000), "1-2s");
        assert_eq!(latency_bucket(9_000), "8s+");
        assert_eq!(count_bucket(0), "0");
        assert_eq!(count_bucket(1), "1");
        assert_eq!(count_bucket(3), "2-5");
        assert_eq!(count_bucket(10), "6-20");
        assert_eq!(count_bucket(50), "21-100");
        assert_eq!(count_bucket(101), "100+");
    }

    #[test]
    fn scrubber_replaces_the_home_directory() {
        assert_eq!(
            scrub_home("/Users/alice/code/secret.rs", "/Users/alice"),
            "~/code/secret.rs"
        );
        assert_eq!(scrub_home("no home here", ""), "no home here");
        assert_eq!(scrub_home("nothing", "/Users/bob"), "nothing");
    }

    #[test]
    fn absolute_paths_become_the_path_marker() {
        // A project/workspace path (and its basename) is removed even after the
        // home prefix is scrubbed.
        assert_eq!(
            scrub_text("/Users/alice/code/secret/main.rs", "/Users/alice"),
            PATH_MARKER
        );
        assert_eq!(
            scrub_text("reading /Users/me/project/src/main.rs failed", "/Users/me"),
            "reading <path> failed"
        );
        // A Windows path outside the home prefix is removed too.
        assert_eq!(scrub_text(r"C:\Users\bob\notes.txt", ""), PATH_MARKER);
        // A path with no home match and no source-frame marker is removed.
        assert_eq!(
            scrub_text("/mnt/share/customer/report.pdf", ""),
            PATH_MARKER
        );
    }

    #[test]
    fn rust_source_frames_are_kept() {
        // Cargo registry frame: home is scrubbed, the path is kept.
        assert_eq!(
            scrub_text(
                "/Users/alice/.cargo/registry/src/index.crates.io-1/serde-1.0.0/src/lib.rs",
                "/Users/alice"
            ),
            "~/.cargo/registry/src/index.crates.io-1/serde-1.0.0/src/lib.rs"
        );
        // A frame from this repository (note the /fox-app/ marker) is kept.
        assert_eq!(
            scrub_text(
                "/Users/runner/work/fox-app/fox-app/crates/foxai-app/src/main.rs",
                "/Users/runner"
            ),
            "~/work/fox-app/fox-app/crates/foxai-app/src/main.rs"
        );
    }

    #[test]
    fn paths_are_only_matched_at_boundaries() {
        assert_eq!(scrub_text("and/or", ""), "and/or");
        assert_eq!(
            scrub_text("https://example.com/foo/bar", ""),
            "https://example.com/foo/bar"
        );
        // A single-segment path is left alone.
        assert_eq!(scrub_text("GET /api", ""), "GET /api");
    }

    fn token(payload: serde_json::Value) -> String {
        use base64::Engine as _;
        let bytes = serde_json::to_vec(&payload).expect("json");
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        format!("header.{body}.signature")
    }

    #[test]
    fn sub_and_ua_are_read_from_the_token() {
        let jwt = token(serde_json::json!({"sub": "user-123", "ua": false}));
        assert_eq!(token_sub(&jwt).as_deref(), Some("user-123"));
        assert_eq!(token_ua_claim(&jwt), Some(false));

        let older = token(serde_json::json!({"sub": "user-9"}));
        assert_eq!(token_sub(&older).as_deref(), Some("user-9"));
        assert_eq!(token_ua_claim(&older), None);

        assert_eq!(token_sub("not-a-jwt"), None);
    }
}
