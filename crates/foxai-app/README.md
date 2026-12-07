# foxai-app

The FinalClues desktop application: a Tauri v2 GUI with three windows, built with
**no Node/npm step**. The UI is static HTML/CSS/JS under `ui/`, served through
`frontendDist`, and talks to Rust through Tauri commands and events.

The `finalclues` CLI launches this binary (`finalclues start` opens the overlay,
`finalclues settings` opens the settings window). The interfaces with fox-api and
fox-realtime are fixed by `contracts/` (C1–C8); server frames follow
`contracts/C3-realtime.md` and `contracts/protocol-types.json`.

## Running

```sh
# One-time: build the macOS audio helper (system audio + microphone). It is
# installed next to the dev binary so `cargo run` finds it; see below.
native/macos-audio-tap/build.sh

# Replay a recorded session (the sample fixture ships with the crate):
cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/sample-session.jsonl

# Open only the settings window:
cargo run -p foxai-app -- --settings

# Normal launch. Connects to fox-realtime; if you are not signed in it shows
# "Sign in to start" (overlay banner + the settings Account section) and keeps
# checking every 10 s.
cargo run -p foxai-app
```

### Dev setup for audio capture

`finalclues-audio-tap` is the macOS sidecar that produces system-audio and
microphone PCM (see `native/macos-audio-tap/`). `native/macos-audio-tap/build.sh`
builds it and copies the result to `target/debug/finalclues-audio-tap`, right next to
the `cargo run` binary. Run it **after** the first `cargo build`, or set
`CARGO_TARGET_DIR` to match your build directory:

```sh
cargo build -p foxai-app
native/macos-audio-tap/build.sh        # -> target/debug/finalclues-audio-tap
```

`foxai-app` resolves the helper in this order: `FOXAI_AUDIO_TAP` (an explicit
override), `finalclues-audio-tap` next to the executable (also the `.app` bundle's
`Contents/MacOS`), then `<repo>/native/macos-audio-tap/.build/finalclues-audio-tap`.
The first run needs Screen Recording (screenshots) and Microphone / System Audio
Recording permissions; a denied permission is surfaced as an overlay message.

`--replay <file.jsonl>` reads one server frame per line and feeds each through
the same routing path the real WebSocket client will use. An optional `t_ms`
field on a line replays that frame at its original offset from the start of the
session, so a recorded session plays back with the original pacing. Lines
starting with `#` and blank lines are ignored.

Logs go to `<data>/logs/app.log` — the file `finalclues logs` tails — via `tracing`.

## Windows

| Label | Page | Behaviour |
|---|---|---|
| `overlay` | `llm-response.html` | The answer panel. Transparent, undecorated, always on top, skipped from the taskbar, shown on all workspaces, hidden from screen capture (`content_protected`), not focusable, and click-through by default (like the legacy overlay). Set `ui.click_through = false` to interact with it. Renderers: marked + Mermaid + math, fit-to-window. |
| `diagram` | `diagram.html` | The diagram panel (same stealth flags as the overlay, but it takes the mouse wheel). Sourced from `DIAGRAM_FILE` or `<data>/diagram.md`; re-read every time it is shown. Toggled with the overlay by `toggle_overlay`. |
| `settings` | `settings.html` | Edits `config.toml` (the same file as `finalclues config`), has an Account section (device-flow sign-in with the user code and Cancel, email, USD balance, Sign out, Add credits; C8 §6), and shows the privacy/usage notice with an Accept button. The only focusable window. |

On macOS the app runs with the **Accessory** activation policy (no Dock icon).
Transparent windows use Tauri's `macOSPrivateApi`.

## Architecture

- `src/frames.rs` — `ServerFrame`, parsed from C3 JSON with serde. Unknown or
  malformed frames fall back to `ServerFrame::Other(serde_json::Value)`.
- `src/router.rs` — `FrameRouter` + the `WindowEmitter` trait. Turns frames
  into the same window events the legacy Electron `backend-bridge.js` produced.
  The emitter is abstracted so routing is unit tested without windows.
- `src/backend.rs` — `FrameSink`/`AppSink` (parse + route inbound frames) and
  `Backend` (the outbound connection, implemented for `RealtimeHandle`) plus
  `DevReplayBackend` (JSON-lines replay).
- `src/mapping.rs` — pure wire-format mappings (config → `config.update`,
  file → `profile.set`, `WorkspaceDelta` → `workspace.sync`, screenshot frames,
  `FatalReason` → a UI action) with unit tests, and the single-flight capture
  gate.
- `src/session.rs` — the live session: login supervision, the realtime
  connection and event loop, the sticky session setup (`config.update`,
  `profile.set`, `workspace.sync` on start/resume/folder change), voice and
  dictation capture, and automatic screenshots.
- `src/layout.rs` — pure placement maths ported from the legacy
  `managers/panel-layout.js` (context/say panels, settings centring,
  content-fitted sizing).
- `src/shortcuts.rs` — the `[shortcuts]` global shortcuts, ported from the
  legacy `main/shortcuts.js` table. Each action maps to a `Command`: capture,
  reset, undo and project paging become frames; the rest act on the windows.
- `src/windows.rs` — creates the windows, applies stealth flags, recomputes the
  panel bounds on every show (following the monitor under the cursor), provides
  the production `TauriEmitter`, and creates the menu-bar tray icon
  (Show/Hide, Start/Stop listening, Settings, Account page, Quit).
- `src/commands.rs` — settings commands backed by `foxai_core::config`,
  `foxai_core::auth`, `foxai_core::device_flow`, `foxai_core::balance` and
  `foxai_core::api`; the device login polls in a background task and emits
  `signin-code` / `signin-status` / `signin-result` to the settings window.
- `src/watcher.rs` — `notify` watcher: saving `config.toml` reloads and applies
  opacity, click-through and shortcuts live.
- `src/logging.rs` — `tracing` to `app.log` via `foxai_core::paths`.
- `ui/bridge.js` — maps the legacy `window.electronAPI` / `window.api` surface
  onto Tauri's `window.__TAURI__` global (`core.invoke` + `event.listen`), so
  the ported page scripts change as little as possible.

The legacy renderer assets (`llm-response.*`, `diagram.*`, `dom-helpers.js`,
`markdown.js`, `mathrender.js`, `focus-targets.js`) and the vendored
`marked.min.js` / `mermaid.min.js` (with their license files) are copied into
`ui/` with their license headers intact.

## Manual smoke checklist

1. `cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/sample-session.jsonl`
   - The overlay appears around 1 s in, docked to the left panel of the monitor
     under the cursor, and is click-through by default (`ui.click_through`) —
     the legacy behaviour. Set `ui.click_through = false` to interact with it.
   - The streamed text updates, then the final answer renders with a
     **Mermaid flowchart** and a syntax-highlighted code block.
   - The panel is invisible in a screen recording / screenshot (content
     protection).
   - The diagram node `C` gets the green focus outline when `window.focus`
     plays.
2. `cargo run -p foxai-app -- --settings`
   - The configuration list matches `finalclues config list`.
   - Editing a value and pressing **Save** writes `config.toml`; running
     `finalclues config get <key>` in a terminal shows the new value.
   - The Account section shows the signed-in email and USD balance, with an Add credits button that opens `<account.site_url>/account/` and a Sign out button.
   - Signed out, the Account section has a **Sign in** button that shows the device code, opens the browser and polls until approved (Cancel stops it).
   - The Notice section shows the current markdown and Accept records it.
3. With the app running, edit `~/.config/finalclues/config.toml` (or
   `FOXAI_CONFIG_DIR`) and confirm `ui.opacity` and `ui.click_through` apply
   without a restart.
4. Press the `[shortcuts]` accelerators: `toggle_overlay` / `toggle_visibility`
   hide/show the overlay + diagram, `click_through` flips the overlay's
   click-through, `settings` opens settings, `screenshot`/`screenshot_continue`
   send `screenshot.add`, and `toggle_voice` starts/stops listening.
5. Launch `foxai-app` a second time: it focuses the existing instance instead
   of starting a new one (creating the overlay/diagram if the first instance
   was started with `--settings`); with `--settings` it opens the settings
   window.
6. The menu-bar tray icon offers Show/Hide overlay, Start/Stop listening
   (its label follows the voice state), Settings…, Account page and Quit.

`tests/` run headless (no window is created); `tests/fixtures/sample-session.jsonl`
is a short realistic session (transcript, an answer with markdown and code, and
a `window.start`/`delta`/`done` carrying a Mermaid diagram).

Icons under `icons/` are placeholder fox-orange circles in the sizes Tauri
needs.
