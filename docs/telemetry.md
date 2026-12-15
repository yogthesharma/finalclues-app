# Telemetry design notes

User-facing configuration is documented in `README.md` ("Telemetry"); the
contract is `contracts/C11-telemetry.md`.

## Crash reports (Sentry)

Both the desktop app (`crates/foxai-app/src/telemetry.rs`) and the CLI
(`crates/foxai-cli/src/telemetry.rs`) initialize Sentry with the same options:

- Release `foxai-app@<version>` / `foxai-cli@<version>`, environment
  `production`/`development`.
- `send_default_pii = false`, `attach_stacktrace = true`, `traces_sample_rate =
  0.0`.
- A `before_send` scrubber (`foxai_core::telemetry::scrub_text`) that replaces
  the home directory with `~` and reduces every other absolute path to
  `<path>` so workspace/project paths and file names never leave the machine.
  Rust source frames (`.rs` under the cargo registry or the repo) keep their
  `~`-scrubbed form.
- Breadcrumbs from the meeting, overlay, screenshot, project, workspace and
  capture modules are dropped; request bodies are never attached; `extra` is
  scrubbed in the app and dropped in the webview.

The `tracing` subscriber integrates `sentry-tracing`: `error!` becomes an event
and `warn!` a breadcrumb.

## TODO: native crash / minidump capture

`minidump` capture is **not enabled**. The `sentry` crate is built with
`default-features = false` and only `backtrace`, `contexts`, `panic`,
`reqwest`, `rustls` and `tracing`. The `minidump` feature pulls in
`sentry-minidump` plus the native `crashpad`/`minidumper` stack, which is a
heavy native dependency the app does not need yet (and would have to be built
and signed per architecture). Panic integration plus the `tracing` error path
covers the JavaScript/React and most Rust failures; native segfaults in the
audio helper or the Tauri webview are not captured.

If native crashes become worth the build weight, enable the `minidump` feature
on the `sentry` dependency in `Cargo.toml`, call `sentry::integrations::minidump::init(&guard)`
after `init_sentry`, and upload the minidump symbols with the existing
`sentry-cli debug-files upload` release step.

## Usage analytics (PostHog)

Desktop only. A small client in `crates/foxai-app/src/telemetry.rs` batches
`POST {host}/batch/` requests, flushed every 30 s and on quit and dropped when
offline (queue capped at 500 events). Every event and property is checked
against the C11 §4 catalog; anything outside it is dropped. The UI never talks
to PostHog directly: it calls the `track` Tauri command, which runs the same
check.

Identity: the account UUID (the access token's `sub` claim) once signed in,
otherwise a random anonymous UUID stored in `<data dir>/telemetry.json`. On
sign-in one `$identify` carries `$anon_distinct_id` and the person properties
`app_version` and `os`. Analytics are sent only when the local `usage_analytics`
switch is on, the build has a key, and the current token's `ua` claim is not
`false`.

## Launch events (C11 §9.2)

- `upgrade_prompt_shown` / `upgrade_clicked` carry `surface` (`credits_card` or
  `settings`). The UI calls `track` from `upgrade.ts`; the Rust client reports
  the first `shown` per surface per app run and drops repeats.
- `onboarding_step` carries `step` (`signed_in`, `permissions_granted`,
  `first_meeting`). Steps already sent are remembered in
  `<data dir>/onboarding.json` (a plain JSON list — never in `config.toml` or
  the credentials file), so each goes out at most once per install.
- Values outside a catalogued enum (and a missing enum property) drop the whole
  event in `telemetry::filter_event`; there is no free-text path into these
  keys.

