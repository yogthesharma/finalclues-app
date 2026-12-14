# FinalClues desktop client (Rust)

> **Source-available, not open source.** This repository is public only so its
> builds can run on GitHub Actions. All rights are reserved: you may view the
> code, but you may not copy, modify, reuse, redistribute or build your own
> versions of it. See [LICENSE](LICENSE). The official app is available only
> from [finalclues.com](https://finalclues.com).

The Rust side of the FinalClues desktop client. It ships as a small command line
tool plus a `foxai-core` library that the Tauri application reuses for
configuration, authentication and API access. The command is installed as both
`finalclues` and the short `fclues` (the same binary; hints use whichever name
you invoked).

- `crates/foxai-core` — configuration, platform paths, file token storage,
  and the typed fox-api client for contracts C1 (tokens), C2 (device login),
  C5 (privacy notice) and C7 (credits and the Bearer rates read). No UI
  dependencies.
- `crates/foxai-cli` — the `finalclues` / `fclues` binaries.
- `crates/foxai-app` — the Tauri app (`foxai-app`) the CLI launches: the
  overlay and the settings window.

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

Every command below can be run as `finalclues` or `fclues`.

| Command | What it does |
|---|---|
| `finalclues` (no command) | Start the app. Same as `finalclues start`. |
| `finalclues setup` | Show the current privacy notice, ask for acceptance, sign in if needed, then ask for microphone, language and project folder. Declining the notice exits non-zero and no login request is made. |
| `finalclues login [--no-browser]` | OAuth 2.0 device flow (C2). Prints the code and verification URL, opens the browser unless `--no-browser`, stores the refresh token in the user-only `credentials` file and saves the device id and email in the config. Says so when you are already signed in. |
| `finalclues logout` | Revoke this device (network errors are ignored) and delete the stored refresh token (the `credentials` file and any legacy keychain entry). Says so when you are already signed out. |
| `finalclues whoami` | `GET /api/me`, showing email, balance and devices. |
| `finalclues buy` | Open `<account.site_url>/account/` in the browser to add credits. |
| `finalclues config get <key>` | Print one value. |
| `finalclues config set <key> <value>` | Validate and set one value. |
| `finalclues config list` | Print every known value plus unknown keys preserved from the file. |
| `finalclues config edit` | Open the file in `$VISUAL`, `$EDITOR`, or the platform editor (`open -t` on macOS, `notepad` on Windows). |
| `finalclues config path` | Print the configuration file path. |
| `finalclues start` | Launch the app detached, with output in `app.log` and a pidfile. On Unix it starts the app in a new session, so it keeps running after the terminal that launched it is closed, until `stop`, the tray Quit or the quit shortcut. When the app is already running this exits 0 and brings the overlay to the front. |
| `finalclues restart` | Stop the app if it is running, then start it. Works when it is not running. |
| `finalclues stop` | Terminate the app (`SIGTERM`, escalating to `SIGKILL` when ignored) and remove the pidfile. |
| `finalclues status` | Whether the app is running, the signed-in email and the balance (or `not logged in`), the config path, and the next command to run. |
| `finalclues logs [-f] [-n N]` | Show the last `N` (default 50) lines of the app log; `-f` follows it. |
| `finalclues settings` | Open the settings window, whether or not the app is running. The app is fully working afterwards, so `start` can still show the overlay. |
| `finalclues show` / `hide` | Show or hide the answer overlay in the running app. |
| `finalclues listen` / `pause` | Start or stop listening to the other side of the call. |
| `finalclues clear` | Clear the current session memory in the running app. |
| `finalclues screenshot` | Take a screenshot and ask about it. |
| `finalclues update [--check]` | Check `<account.download_url>/releases/latest.json` for a newer version. `--check` only reports it; otherwise the platform archive (`.tar.gz` on macOS, `.zip` on Windows) is downloaded, checksum-verified and installed: on macOS over `finalclues`, `fclues` and `~/Applications/FinalClues.app`, on Windows over `finalclues.exe`, `fclues.exe` and `foxai-app.exe`. |
| `finalclues permissions` | Open the permission checklist (microphone, system audio, screen recording) in the running app. |
| `finalclues version` | Client version and platform (`macos-arm64`, `macos-x64`, `windows-x64`, …). |

`show`, `hide`, `listen`, `pause`, `clear` and `screenshot` control the running
app; when it is not running they print a message and exit non-zero. They use the
app's `--action <show|hide|listen|pause|clear|screenshot|settings>` argument,
which the Tauri single-instance handler performs in the process that is already
running.

`start` is terminal-first. In a terminal it accepts the privacy notice and runs
the device login when needed, then launches. Without a terminal it launches and
prints that `finalclues login` is needed; an unreachable server prints a clear
message and still launches. `login`/`logout` are no-ops with a message when you
are already signed in or out.

The client string sent to the backend is `fox-app/<version>`.

`finalclues start` looks for the GUI in this order: `$FOXAI_APP_BIN`; the executable
inside `~/Applications/FinalClues.app` (the bundle installed by the release tarball,
whose binary in `Contents/MacOS` is started directly so `finalclues stop` and
`finalclues status` keep working); then `foxai-app` (`foxai-app.exe` on Windows)
next to the `finalclues` binary for development builds. If none exists the command
prints a "GUI not installed yet" message and exits non-zero. GUI output goes to
`<data dir>/logs/app.log`; the pidfile is `<data dir>/finalclues.pid` and records
the executable path, so a reused pid of an unrelated process is neither treated
as running nor stopped. A launch that exits immediately reports the last log
lines. Concurrent `start` calls are serialised and create only one instance. The
app is detached from the terminal: on Unix it is put in its own session
(`setsid`) and on Windows created detached, so closing the terminal window does
not `SIGHUP` or kill it; it keeps running until `finalclues stop`, the tray Quit
or the quit shortcut.

## Configuration

**Path:** `~/.config/finalclues/config.toml` on macOS, `%APPDATA%\finalclues\config.toml`
on Windows, `$XDG_CONFIG_HOME/finalclues/config.toml` (usually `~/.config`) on other
Unix systems. A macOS install deliberately uses `~/.config` rather than
`~/Library/Application Support`, matching the path documented to users and
`AGENTS.md`.

**Secrets:** the refresh token is never written here. It lives in a `credentials`
file (JSON `{"refresh_token": "..."}`, mode 0600) in the app data directory —
`~/Library/Application Support/finalclues/` on macOS, `%LOCALAPPDATA%\finalclues\`
on Windows, `$XDG_DATA_HOME/finalclues/` (usually `~/.local/share`) on other Unix
systems — readable only by the user. A file is used instead of the OS keychain
because ad-hoc signed macOS builds have no Developer ID, so the keychain asks for
the login password again after every update. On first run the old keychain entry
(service `finalclues`, account `refresh_token`) is read once, moved into the file
and deleted. The access token is kept in memory for the lifetime of one command
only.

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
| `meeting.folder_mode` | string | `"assist"` | default mode for Series meetings (`notes` or `assist`) |
| `meeting.quick_mode` | string | `"assist"` | default mode for Quick meetings (`notes` or `assist`) |
| `meeting.silence_prompt_minutes` | int | `3` | offer to end the meeting after this many silent minutes (`0` disables the prompt) |
| `meeting.silence_end_minutes` | int | `10` | end the meeting after this many silent minutes (`0` never ends it) |
| `voice.capture_mic` | bool | `true` | capture the microphone as well as system audio |
| `voice.programming_language` | string | `"python"` | preferred language for answers |
| `voice.spoken_language` | string | `"en"` | language spoken in meetings (ISO-639-1, or `auto` to detect) |
| `voice.auto_screenshot` | bool | `true` | allow screenshots when a question refers to the screen |
| `voice.stt_keyterms` | list of string | `[]` | terms to bias speech recognition towards |
| `project.workspace_dir` | string | `""` | folder shared as project mode; empty disables it |
| `coach.enabled` | bool | `true` | watch the connected project and screen for proactive code-coach notes |
| `coach.excluded_apps` | list of string | `[]` | window owner names (e.g. `1Password`) that are never captured automatically |
| `profile.resume_path` | string | `""` | résumé file to attach |
| `profile.profile_path` | string | `""` | profile file to attach |
| `shortcuts.screenshot` | string | `"Ctrl+Alt+S"` | screenshot accelerator |
| `shortcuts.toggle_overlay` | string | `"CmdOrCtrl+Shift+Space"` | show/hide the answer overlay |
| `shortcuts.cycle_tabs` | string | `"Ctrl+Alt+T"` | select the next tab (Design, Code, Notes) in the answer overlay |
| `shortcuts.toggle_mode` | string | `"Ctrl+Alt+A"` | switch the live meeting between Notes and Assist |
| `shortcuts.error_capture` | string | `"Ctrl+Alt+E"` | capture an error from the screen |
| `shortcuts.dictation` | string | `"Ctrl+Alt+M"` | start/stop dictation |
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
| `FOXAI_DATA_DIR` | Replace the directory holding logs, the pidfile and the `credentials` file. |
| `FOXAI_APP_BIN` | Explicit path of the GUI binary for `start`/`settings`. |
| `FOXAI_DISABLE_KEYCHAIN` | `1` uses an in-memory token store. For tests only. |
| `RUST_LOG` | Log filter for the rotating CLI log in `<data dir>/logs/cli.log`. |

## Telemetry

FinalClues sends **error reports to Sentry** and **usage events to PostHog**
(C11). Both are off when their build-time key is empty, and nothing is sent from
a debug build unless `FOXAI_TELEMETRY_DEV=1`.

Build-time keys (`option_env!`; empty or missing = off):

| Variable | Purpose |
|---|---|
| `FOXAI_SENTRY_DSN` | Sentry DSN for crash reports. |
| `FOXAI_POSTHOG_API_KEY` | PostHog project key for usage analytics. |
| `FOXAI_POSTHOG_HOST` | PostHog host; defaults to `https://us.i.posthog.com`. |

Runtime environment switches:

| Variable | Purpose |
|---|---|
| `DO_NOT_TRACK=1` | Turns crash reports and analytics off. |
| `FOXAI_NO_TELEMETRY=1` | Turns crash reports and analytics off. |
| `FOXAI_TELEMETRY_DEV=1` | Lets a debug build send. |

Local switches (in `config.toml` via `finalclues config set`, and in
**Settings → Privacy**); a change takes effect at once, no restart:

| Key | Default | Meaning |
|---|---|---|
| `telemetry.crash_reports` | `true` | Send crash reports — no meeting content is ever included. |
| `telemetry.usage_analytics` | `true` | Send usage analytics — counts and timings only. |

Analytics are sent only when the local switch is on **and** the current access
token's `ua` claim is not `false` (C11 §3). Turning the local switch off sends
one `telemetry_opted_out` and drops the queue.

Release builds take the keys from the GitHub secrets `FOXAI_SENTRY_DSN`,
`FOXAI_POSTHOG_API_KEY` and `FOXAI_POSTHOG_HOST`. The secrets `SENTRY_AUTH_TOKEN`,
`SENTRY_ORG` and `SENTRY_PROJECT` upload debug symbols (dSYM/PDB) and UI source
maps and create the `foxai-app@<version>` release; that step is skipped cleanly
when `SENTRY_AUTH_TOKEN` is absent.

**Never sent:** transcripts, audio, prompts, AI answers, agent questions or
answers, screenshots, screen or OCR text, résumé or profile text, project or
workspace files or file names, meeting titles, folder names, notes, emails,
names, IP addresses, or full file paths. Events carry counts, durations, enums,
booleans, versions and ids only; the event catalog is
`contracts/C11-telemetry.md` §4 and anything outside it is dropped. Error
reports replace the home folder with `~`, drop breadcrumbs from the meeting,
overlay, screenshot, project, workspace and capture modules, and never attach
local variables or request bodies.

Project access is read-only: while a project is connected, its source files,
`git status` and the working-tree diff (capped at 60 KB) are sent to fox-realtime.
The Code tab can also show one shared file's text in the overlay (`project_file_text`),
read from the scanner's in-memory copy rather than the disk and capped at
200 KB / 4000 lines; a file the scanner skipped (a secret or an ignored file)
stays unreadable there. The tab is a compact IDE: the tree marks files changed
since the meeting's baseline scan, named by the coach, or carrying open notes,
and the viewer shows the agent's lines with inline note callouts.
The code coach's screen change detector keeps a 64×40 grayscale thumbnail on this
machine and never uploads it; it only decides when to take a normal screenshot.

Native crash/minidump capture is not enabled; see `docs/telemetry.md`.

## Self-update

`finalclues update` fetches `<account.download_url>/releases/latest.json` (see
`docs/releasing.md` for the manifest format and the release pipeline), compares
its `version` with the running version using semver, and — when a newer version
exists — downloads the archive for the current platform (`.tar.gz` on macOS,
`.zip` on Windows), verifies its SHA-256, stops the running app (`finalclues
stop`), installs the new files, and restarts the app if it had been running.
`finalclues update --check` only prints whether a newer version is available.

On macOS the `finalclues` binary is replaced (staged next to the target and
renamed, so a failure keeps the old binary), the `fclues` symlink next to it is
refreshed, and `~/Applications/FinalClues.app` is replaced (the old bundle is
moved to a backup, restored if the swap fails).

On Windows the installer puts `finalclues.exe`, `fclues.exe` and `foxai-app.exe`
in one folder (`%LOCALAPPDATA%\finalclues\bin`) and the CLI finds the app as
`foxai-app.exe` next to itself. A running `.exe` cannot be overwritten or
deleted but can be renamed, so each executable is staged next to its target, the
existing file is renamed aside to `<name>.old-<pid>`, and the staged file is
renamed into place (the old file is restored if that fails). Because
`fclues.exe` is a copy of the CLI, both `finalclues.exe` and `fclues.exe` are
replaced no matter which name the update was run through. The running CLI's own
previous file cannot be deleted while it runs, so the leftover `*.old-*` files
are removed at the start of the next update.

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
- **Rates (C7):** the app reads `GET /api/billing/rates` with the device Bearer
  token for the mode button's per-mode rate and minutes-left hints. The result
  is cached for five minutes and refreshed after a meeting ends or a top-up is
  detected; a failure or an older server (`404`) silently shows no rate text.

## Tests

Tests never use the network, the real keychain or the real home directory:

- config defaults, comment/unknown-key preservation, typing and range errors;
- the device flow against `wiremock` (success, pending, slow_down, denied,
  expired), with injected short polling intervals;
- refresh rotation (new token stored) and `401` handling (token deleted);
- notice download and acceptance;
- the Bearer rates read (parsing, `404`/`401` fallback, refresh and retry, a
  malformed body) and the app's five-minute rates cache expiry;
- self-update against a local `wiremock` server and an in-process `tar.gz` or
  `.zip`: up to date, a newer version installing into a temporary install
  directory, a bad checksum aborting without changing any file, a manifest
  missing the current platform, zip extraction (including a rejected path
  traversal) and the Windows rename-aside replacement (both CLI names, and the
  `fclues.exe` fallback) run on any host;
- CLI smoke tests with `assert_cmd` for `version`, `config set/get/list/path`,
  `status`, the `fclues` name, `logout` while signed out and the control
  commands while the app is not running, using temporary `FOXAI_CONFIG_DIR` and
  `FOXAI_DATA_DIR` directories and no network.

## Design for the Tauri app

`foxai-core` is UI-free and reusable:

- `config::ConfigFile` for reads and comment-preserving writes;
- `token_store::{TokenStore, FileTokenStore, CachedTokenStore, MigratingTokenStore}` for
  the user-only `credentials` file (with a one-time migration from the keychain);
- `auth::AuthManager` for login, refresh and notice acceptance, with
  `api::ApiClient` for the raw C1/C2/C5 endpoints.

The future app can keep one `AuthManager` for the whole process; the CLI creates
one per invocation because its access token cache is intentionally in-memory
only.
