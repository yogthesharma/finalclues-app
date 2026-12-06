# foxai-app

The Fox AI desktop application: a Tauri v2 GUI with three windows, built with
**no Node/npm step**. The UI is static HTML/CSS/JS under `ui/`, served through
`frontendDist`, and talks to Rust through Tauri commands and events.

The `foxai` CLI launches this binary (`foxai start` opens the overlay,
`foxai settings` opens the settings window). The interfaces with fox-api and
fox-realtime are fixed by `contracts/` (C1–C5); server frames follow
`contracts/C3-realtime.md` and `contracts/protocol-types.json`.

## Running

```sh
# Replay a recorded session (the sample fixture ships with the crate):
cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/sample-session.jsonl

# Open only the settings window:
cargo run -p foxai-app -- --settings

# Normal launch (windows start hidden until a frame arrives; the realtime
# client job wires up the live connection):
cargo run -p foxai-app
```

`--replay <file.jsonl>` reads one server frame per line and feeds each through
the same routing path the real WebSocket client will use. An optional `t_ms`
field on a line replays that frame at its original offset from the start of the
session, so a recorded session plays back with the original pacing. Lines
starting with `#` and blank lines are ignored.

Logs go to `<data>/logs/app.log` — the file `foxai logs` tails — via `tracing`.

## Windows

| Label | Page | Behaviour |
|---|---|---|
| `overlay` | `llm-response.html` | The answer panel. Transparent, undecorated, always on top, skipped from the taskbar, shown on all workspaces, hidden from screen capture (`content_protected`), not focusable, and click-through by default (like the legacy overlay). Set `ui.click_through = false` to interact with it. Renderers: marked + Mermaid + math, fit-to-window. |
| `diagram` | `diagram.html` | The diagram panel (same stealth flags as the overlay, but it takes the mouse wheel). Sourced from `DIAGRAM_FILE` or `<data>/diagram.md`; re-read every time it is shown. Toggled with the overlay by `toggle_overlay`. |
| `settings` | `settings.html` | Edits `config.toml` (the same file as `foxai config`), shows account status, and shows the privacy/usage notice with an Accept button. The only focusable window. |

On macOS the app runs with the **Accessory** activation policy (no Dock icon).
Transparent windows use Tauri's `macOSPrivateApi`.

## Architecture

- `src/frames.rs` — `ServerFrame`, parsed from C3 JSON with serde. Unknown or
  malformed frames fall back to `ServerFrame::Other(serde_json::Value)`.
- `src/router.rs` — `FrameRouter` + the `WindowEmitter` trait. Turns frames
  into the same window events the legacy Electron `backend-bridge.js` produced.
  The emitter is abstracted so routing is unit tested without windows.
- `src/backend.rs` — `Backend` (the sink the realtime client will call),
  `AppSink` (parse + route), and `DevReplayBackend` (JSON-lines replay).
- `src/layout.rs` — pure placement maths ported from the legacy
  `managers/panel-layout.js` (context/say panels, settings centring,
  content-fitted sizing).
- `src/shortcuts.rs` — `[shortcuts]` global shortcuts. `toggle_overlay` shows or
  hides the overlay + diagram; `click_through` flips `ui.click_through`;
  `screenshot`, `error_capture` and `dictation` emit internal events and are
  logged for now.
- `src/windows.rs` — creates the windows, applies stealth flags, recomputes the
  panel bounds on every show (following the monitor under the cursor), and
  provides the production `TauriEmitter`.
- `src/commands.rs` — settings commands backed by `foxai_core::config`,
  `foxai_core::auth` and `foxai_core::api`.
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
   - The configuration list matches `foxai config list`.
   - Editing a value and pressing **Save** writes `config.toml`; running
     `foxai config get <key>` in a terminal shows the new value.
   - The Account section shows the signed-in email/plan/minutes when logged in.
   - The Notice section shows the current markdown and Accept records it.
3. With the app running, edit `~/.config/foxai/config.toml` (or
   `FOXAI_CONFIG_DIR`) and confirm `ui.opacity` and `ui.click_through` apply
   without a restart.
4. Press the `[shortcuts]` accelerators: `toggle_overlay` hides/shows the
   overlay + diagram, `click_through` flips the overlay's click-through, and
   `screenshot`/`error_capture`/`dictation` log `global shortcut pressed` in
   `app.log`.
5. Launch `foxai-app` a second time: it focuses the existing instance instead
   of starting a new one (creating the overlay/diagram if the first instance
   was started with `--settings`); with `--settings` it opens the settings
   window.

`tests/` run headless (no window is created); `tests/fixtures/sample-session.jsonl`
is a short realistic session (transcript, an answer with markdown and code, and
a `window.start`/`delta`/`done` carrying a Mermaid diagram).

Icons under `icons/` are placeholder fox-orange circles in the sizes Tauri
needs.
