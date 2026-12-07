# FinalClues desktop client (Rust)

The Rust side of the FinalClues desktop client. It ships as a small `finalclues`
command line tool plus a `foxai-core` library that the Tauri application will
reuse for configuration, authentication and API access.

- `crates/foxai-core` — configuration, platform paths, keychain token storage,
  and the typed fox-api client for contracts C1 (tokens), C2 (device login) and
  C5 (privacy notice). No UI dependencies.
- `crates/foxai-cli` — the `finalclues` binary.
- The Tauri app (`foxai-app`) is not part of this repository yet. `finalclues start`
  and `finalclues settings` already know how to launch it.

Interfaces with the other FinalClues projects are fixed in `contracts/`. The
`legacy/` directory is the Electron app being ported and is never built.

## Build and verify

Rust **stable** is required (edition 2024, pinned in `rust-toolchain.toml` with
`rustfmt` and `clippy`).

```sh
cargo build
cargo test
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
```

The same three checks run on macOS and Windows in
`.github/workflows/ci.yml`.

## Commands

| Command | What it does |
|---|---|
| `finalclues setup` | Show the current privacy notice, ask for acceptance, sign in if needed, then ask for microphone, language and project folder. Declining the notice exits non-zero and no login request is made. |
| `finalclues login [--no-browser]` | OAuth 2.0 device flow (C2). Prints the code and verification URL, opens the browser unless `--no-browser`, stores the refresh token in the keychain and saves the device id and email in the config. |
| `finalclues logout` | Revoke this device (network errors are ignored) and delete the keychain entry. |
| `finalclues whoami` | `GET /api/me`, showing email, balance and devices. |
| `finalclues buy` | Open `<account.site_url>/account/` in the browser to add credits. |
| `finalclues config get <key>` | Print one value. |
| `finalclues config set <key> <value>` | Validate and set one value. |
| `finalclues config list` | Print every known value plus unknown keys preserved from the file. |
| `finalclues config edit` | Open the file in `$VISUAL`, `$EDITOR`, or the platform editor (`open -t` on macOS, `notepad` on Windows). |
| `finalclues config path` | Print the configuration file path. |
| `finalclues start` | Launch the GUI detached, with output in `app.log` and a pidfile. Refuses to start twice. |
| `finalclues stop` | Terminate the GUI (`SIGTERM` / `taskkill`) and remove the pidfile. |
| `finalclues status` | Whether the app is running, the signed-in email and the balance (or `not logged in`), and the config path. |
| `finalclues logs [-f] [-n N]` | Show the last `N` (default 50) lines of the app log; `-f` follows it. |
| `finalclues settings` | Same launcher as `start` with `--settings`. |
| `finalclues update [--check]` | Check `<account.download_url>/releases/latest.json` for a newer version. `--check` only reports it; otherwise the tarball is downloaded, checksum-verified and installed over `finalclues` and `~/Applications/FinalClues.app`. |
| `finalclues version` | Client version and platform (`macos-arm64`, `macos-x64`, `windows-x64`, …). |

The client string sent to the backend is `fox-app/<version>`.

`finalclues start` looks for the GUI in this order: `$FOXAI_APP_BIN`; the executable
inside `~/Applications/FinalClues.app` (the bundle installed by the release tarball,
whose binary in `Contents/MacOS` is started directly so `finalclues stop` and
`finalclues status` keep working); then `foxai-app` (`foxai-app.exe` on Windows)
next to the `finalclues` binary for development builds. If none exists the command
prints a "GUI not installed yet" message and exits non-zero. GUI output goes to
`<data dir>/logs/app.log`; the pidfile is `<data dir>/finalclues.pid`.

## Configuration

**Path:** `~/.config/finalclues/config.toml` on macOS, `%APPDATA%\finalclues\config.toml`
on Windows, `$XDG_CONFIG_HOME/finalclues/config.toml` (usually `~/.config`) on other
Unix systems. A macOS install deliberately uses `~/.config` rather than
`~/Library/Application Support`, matching the path documented to users and
`AGENTS.md`.

**Secrets:** the refresh token is never written here. It lives in the OS
keychain (service `finalclues`, account `refresh_token`). The access token is kept
in memory for the lifetime of one command only.

The default URLs point at the production domain, `finalclues.com` (the
contracts spell these as `api.<domain>`, `rt.<domain>`, `dl.<domain>` and
`<SITE_URL>`). Override them in `[account]` for staging or self-hosted setups.

### Schema

All keys have defaults except that shortcut actions are always filled in when
the file only contains some of them.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `account.api_base_url` | string | `https://api.finalclues.com` | fox-api base URL |
| `account.realtime_url` | string | `wss://rt.finalclues.com/ws` | fox-realtime WebSocket URL |
| `account.download_url` | string | `https://dl.finalclues.com` | base URL serving `releases/latest.json` for `finalclues update` |
| `account.site_url` | string | `https://finalclues.com` | website base URL for the account page and `finalclues buy` |
| `account.device_id` | string | `""` | device id assigned at login (written automatically) |
| `account.email` | string | `""` | email cached at login for `finalclues status` |
| `voice.capture_mic` | bool | `true` | capture the microphone as well as system audio |
| `voice.programming_language` | string | `"python"` | preferred language for answers |
| `voice.auto_screenshot` | bool | `true` | allow screenshots when a question refers to the screen |
| `voice.stt_keyterms` | list of string | `[]` | terms to bias speech recognition towards |
| `project.workspace_dir` | string | `""` | folder shared as project mode; empty disables it |
| `profile.resume_path` | string | `""` | résumé file to attach |
| `profile.profile_path` | string | `""` | profile file to attach |
| `shortcuts.screenshot` | string | `"CmdOrCtrl+Shift+S"` | screenshot accelerator |
| `shortcuts.toggle_overlay` | string | `"CmdOrCtrl+Shift+Space"` | show/hide the answer overlay |
| `shortcuts.error_capture` | string | `"CmdOrCtrl+Shift+E"` | capture an error from the screen |
| `shortcuts.dictation` | string | `"Alt+M"` | start/stop dictation |
| `ui.opacity` | float | `0.95` | overlay opacity, between 0.0 and 1.0 |
| `ui.click_through` | bool | `false` | let mouse clicks pass through the overlay |
| `notice.accepted_version` | int | `0` | privacy notice version accepted by the user |

`config get/set` address keys as dotted paths. Values are type-checked against
the schema; setting an unknown key fails with the list of valid keys. Lists
accept either comma-separated values (`a,b`) or a JSON array
(`["a","b"]`). Unknown keys written by a newer version are preserved, as are
comments, because writes go through `toml_edit`.

### Environment variables

| Variable | Purpose |
|---|---|
| `FOXAI_CONFIG_DIR` | Replace the directory holding `config.toml` (tests, portable installs). |
| `FOXAI_DATA_DIR` | Replace the directory holding logs and the pidfile. |
| `FOXAI_APP_BIN` | Explicit path of the GUI binary for `start`/`settings`. |
| `FOXAI_DISABLE_KEYCHAIN` | `1` uses an in-memory token store. For tests only. |
| `RUST_LOG` | Log filter for the rotating CLI log in `<data dir>/logs/cli.log`. |

## Self-update

`finalclues update` fetches `<account.download_url>/releases/latest.json` (see
`docs/releasing.md` for the manifest format and the release pipeline), compares
its `version` with the running version using semver, and — when a newer version
exists — downloads the tarball for the current platform, verifies its SHA-256,
stops the running app (`finalclues stop`), then replaces the `finalclues` binary (staged
next to the target and renamed, so a failure keeps the old binary) and
`~/Applications/FinalClues.app` (the old bundle is moved to a backup, restored if
the swap fails). `finalclues update --check` only prints whether a newer version is
available. Windows is not supported yet and the command refuses with a clear
message.

## Authentication behaviour

- **Device login (C2):** `POST /api/device/code`, show `user_code` and open
  `verification_uri_complete`, then poll `POST /api/device/token`.
  `authorization_pending` keeps the interval, `slow_down` adds 5 seconds,
  `access_denied` and `expired_token` stop with a clear message.
- **Refresh (C1):** the access token is refreshed when it has less than five
  minutes left. Every refresh rotates the refresh token; the new one is stored
  immediately. Any `401` deletes the stored token and reports "your session has
  expired; run `finalclues login`".
- **Notice (C5):** `finalclues setup` and `finalclues login` fetch `GET /api/notice`,
  download and print the markdown, and ask for acceptance. Accepting calls
  `POST /api/notice/accept`, caches the returned access token and records the
  version in `[notice]`.

## Tests

Tests never use the network or the real keychain:

- config defaults, comment/unknown-key preservation, typing and range errors;
- the device flow against `wiremock` (success, pending, slow_down, denied,
  expired), with injected short polling intervals;
- refresh rotation (new token stored) and `401` handling (token deleted);
- notice download and acceptance;
- self-update against a local `wiremock` server and an in-process `tar.gz`:
  up to date, a newer version installing into a temporary install directory,
  a bad checksum aborting without changing any file, and a manifest missing the
  current platform;
- CLI smoke tests with `assert_cmd` for `version`, `config set/get/list/path`
  and `status`, using a temporary `FOXAI_CONFIG_DIR`.

## Design for the Tauri app

`foxai-core` is UI-free and reusable:

- `config::ConfigFile` for reads and comment-preserving writes;
- `token_store::{TokenStore, KeyringTokenStore}` for the keychain;
- `auth::AuthManager` for login, refresh and notice acceptance, with
  `api::ApiClient` for the raw C1/C2/C5 endpoints.

The future app can keep one `AuthManager` for the whole process; the CLI creates
one per invocation because its access token cache is intentionally in-memory
only.
