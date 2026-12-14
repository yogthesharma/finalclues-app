# foxai-app

The FinalClues desktop application: a Tauri v2 GUI with **two windows**, built
with **no Node/npm step**. The UI is static HTML/CSS/JS under `ui/`, served
through `frontendDist`, and talks to Rust through Tauri commands and events.

The `fclues` / `finalclues` CLI launches this binary (`start` opens the overlay,
`settings` opens the settings window). On Unix `start` puts the app in its own
session (`setsid`), so it survives the terminal that launched it being closed;
the app also ignores `SIGHUP` as a second line of defence. Control commands use
`--action <show|hide|listen|pause|clear|screenshot|settings>`; a second launch
forwards that argument to the running instance through the single-instance
plugin. The interfaces with fox-api and fox-realtime are fixed by `contracts/`
(C1–C8 and C11–C15); server frames follow `contracts/C3-realtime.md`,
`contracts/C13-design-board.md`, `contracts/C14-code-coach.md`,
`contracts/C15-topic-judge-and-workspace.md` and
`contracts/protocol-types.json`.

## Running

```sh
# One-time: build the macOS audio helper (system audio + microphone). It is
# installed next to the dev binary so `cargo run` finds it; see below.
native/macos-audio-tap/build.sh

# Replay a recorded session (the sample fixture ships with the crate):
cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/sample-session.jsonl

# Reproduce the signed-out card without a real account:
cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/signed-out-session.jsonl

# Open only the settings window:
cargo run -p foxai-app -- --settings

# Normal launch. Connects to fox-realtime; when you are not signed in the
# overlay shows its own Sign in card (device flow in the overlay) and keeps
# checking every 10 s, so `fclues login` in a terminal is picked up.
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
Recording permissions. Because the app is launched by the `fclues` CLI, macOS
asks about the terminal app it was started from, not about FinalClues itself; the
permission checklist names that app (or says "your terminal app"), and a denied
permission or a missing helper is shown as a card in the overlay with an Open
System Settings (or copy-the-build-command) button.

`--replay <file.jsonl>` reads one server frame per line and feeds each through
the same routing path the real WebSocket client will use — including the overlay
state (cards, status bar), so a replayed `hello.error` shows the same card as a
live session. An optional `t_ms` field on a line replays that frame at its
original offset from the start of the session, so a recorded session plays back
with the original pacing. Lines starting with `#` and blank lines are ignored.

Logs go to `<data>/logs/app.log` — the file `finalclues logs` tails — via `tracing`.

## Windows

| Label | Page | Behaviour |
|---|---|---|
| `overlay` | `overlay.html` | The only window: one transparent, undecorated, always-on-top window, horizontally centred near the top of the monitor under the cursor, skipped from the taskbar, shown on all workspaces, hidden from screen capture (`content_protected`), and click-through over the live meeting only (like the legacy overlay). It holds three mutually exclusive routes: **home** (Quick meeting / Series meeting and the meetings list), **meeting** (the live overlay, or a saved meeting opened read-only) and **settings**. The glass/opacity look applies to the live meeting route only; home, settings and a saved meeting are fully solid and take the whole mouse. Home and settings make the window focusable, and a saved meeting does too; the live meeting is non-focusable except while naming a series with "Save as series". |

Settings, permissions, the shortcut list, sign-in and the privacy notice are
views inside this window. Settings edits `config.toml` (the same file as
`finalclues config`) grouped into Meeting / About you / Overlay / Shortcuts /
Permissions / Account, with the account card (device-flow sign-in, email,
balance, Sign out, Add credits; C8 §6) and the notice with an Accept button.

On macOS the app runs with the **Accessory** activation policy (no Dock icon).
Transparent windows use Tauri's `macOSPrivateApi`.

### The overlay

Top to bottom:

1. **Status bar** — logo, connection state (`connecting`, `connected`,
   `reconnecting`, `offline`), a Notes/Assist mode button, a listening pill, a
   balance warning when the credits/minutes are gone, the project chip, and icon
   buttons: camera (takes the same screenshot as the shortcut: `mode: "new"`,
   spinner while it captures, a short error toast when Screen Recording is
   denied, tooltip names the shortcut), listen/pause, clear, settings, end
   meeting, save-as-series and hide.
2. **Heard** — the live transcription from `transcript.segment` and
   `transcript.partial`; partial text is muted and italic, final text normal, the
   last 8 turns are kept and the list scrolls to the newest line. Height is
   clamped.
3. **Say** — the spoken answer from the chat.answer events
   (`transcription-llm-response-start` / `-chunk` / `transcription-llm-response`),
   streamed as markdown in the largest type; `script-error` shows an inline
   "answer failed" block under it. A typed question (`chat.ask` →
   `chat.reply.*`) uses the same panel. In Notes mode the panel shows the calm
   "transcribing" hint instead.
4. **Details** — tabs for the primary panel answers. `window.start` carries a
   `view`; the router maps it to a tab and forwards `view`/`tab` on
   `window-start`, `window-delta` and `display-llm-response`:
   `workflow` → **Design** (Mermaid, `window.focus` highlights a node),
   `code`/`project` → **Code**, `qa`/`mcq`/`intro`/`story` (and anything else) →
   **Notes**. Each tab keeps its latest content, content that *starts a topic*
   selects its own tab even when the current tab already has content (a new or
   restored design board, or a `window.start` for another view), while
   incremental board edits never steal the tab the user is reading. Empty tabs
   show a short hint, and the whole area stays hidden until there is something
   to show. `cycle_tabs` (default `Ctrl+Alt+T`) selects the next tab,
   since the overlay may be click-through; `scroll_*` shortcuts and the project
   paging shortcuts keep working.

   **Panel history (C15).** The topic judge can archive the panel and start a new
   topic: `panel.clear` empties the detail tabs and coach notes and shows a calm
   "New topic" empty state, while `panel.history` fills the **Earlier** menu in
   the detail header (only when the archive has items). Picking an archived
   topic sends `panel.restore` with the item the server sent, and the server
   refills the panel with `board.active` + `board.snapshot` or
   `window.start` + `window.done`. Boards stay in the board list; nothing is
   deleted. The app announces the `panel_history` hello feature, so servers that
   do not know it keep the old `window.close` behaviour.

   **Project view (C15).** While a project is connected, the Code tab is a
   compact IDE instead of an answer panel: a 200 px collapsible file tree on the
   left, the selected file filling the rest, and the commands strip plus a
   one-line coach status above. The tree is built from the same file list
   `workspace.sync` sent (`project_tree` / `project-files`, which also carries
   the paths changed after the meeting's baseline scan), marks files changed,
   named by a coach note or the answer, and their count of open notes, and opens
   the folders a newly changed/highlighted file lives in. Arrow keys and Enter
   move through it.

   The viewer shows the text the scanner already shared (`project_file_text`,
   never a fresh disk read) with line numbers and the overlay's highlighting.
   Open coach notes sit inline under their line as small callouts; the ones that
   name no file, and the resolved notes folded under "Done", sit at the bottom.
   Fences in the code-window answer that name a file appear as collapsed
   "Suggested change" blocks with a copy button; the rest of that answer is not
   rendered, because the Say panel already carries it. A note or change opens
   its file automatically unless the reader picked one in the last 20 s.
   **Open in editor** asks the detected editor (`vscode://`, `cursor://`,
   `windsurf://`, `idea://`, `zed://`) to show the file. Nothing is ever written.
   With no project (a LeetCode screenshot, say), the Code tab keeps rendering
   the solution answer as before.

### Notes and Assist

Every live meeting has a mode. Quick and Series meetings both start in
**Assist** (live answers); Settings → Meeting sets
both defaults. The compact mode button in the status bar and the
`toggle_mode` shortcut (default `Ctrl+Alt+A`) send `meeting.mode`; the server's
`meeting.mode` echo is the source of truth for the button, the status tooltip
and the meeting document, which records each confirmed change with a timestamp.

In Notes mode the Say panel shows "Notes mode — transcribing. Press <shortcut>
for live answers" instead of a spinner, and asking (a typed question or a
screenshot) shows an informational "Switch to Assist to ask" toast with a switch
button — never an error card. `mode_notes` error codes from `chat.ask`,
`screenshot.add`, `error.capture` and `chat.reply.error` map to the same toast.
Switching back to Assist resumes answers from the next turn. Heard and the AI
topic keep running in both modes. The mode button's tooltip reads
`GET /api/billing/rates` (C7 v3) with the device Bearer token and adds the
current mode's rate and, when the server publishes them, minutes left for that
mode. The read is cached for five minutes and refreshed after a meeting ends or
a top-up is detected; a signed-out app, an older server (`404`), `401` or a
malformed response simply shows no rate text.

The edge states are cards with an icon, one sentence and a button, and each one
clears itself when the state recovers:

| State | Card |
|---|---|
| signed out | "Sign in" runs the C2 device flow in the overlay (user code, open the browser, cancel, denied/expired + retry) and mentions `fclues login`; the settings window is never opened on the user's behalf, and a terminal login is picked up by the supervisor. |
| notice not accepted | Accept in the overlay (or read it in settings). |
| out of credits | Add credits, retry. |
| server unreachable / reconnecting | Retry (or automatic reconnect). |
| microphone / screen recording denied, helper missing | Open System Settings (or copy the build command), retry/dismiss. |
| replaced by another device / update required | Quit, or copy `fclues update`. |
| idle and ready | a hint with the listen shortcut and `fclues listen` (no button, so clicks still pass through). |

The page calls the `overlay_state` command on load, so an event emitted while it
was still loading is not lost, and then follows `overlay-state` events.

## Architecture

- `src/frames.rs` — `ServerFrame`, parsed from C3 JSON with serde. It includes
  C13's board frames and C15's `panel.clear` / `panel.history` (the archive
  item is passed through as JSON, so the app needs no copy of its content).
  Unknown or malformed frames fall back to `ServerFrame::Other(serde_json::Value)`.
- `src/router.rs` — `FrameRouter` + the `WindowEmitter` trait. Turns frames
  into the window events the renderers consume (`panel-clear`,
  `panel-history`, board and coach events included), maps each primary `view` to
  its overlay tab (`tab_for_view`), and forwards `view`/`tab` with every
  `window-delta` and `display-llm-response`. The emitter is abstracted so
  routing is unit tested without windows.
- `src/overlay.rs` — the overlay state: `OverlayStore` + the pure mapping from
  frames/connection/capture failures to cards (`card_for`, `observe_frame`,
  `fatal_outcome`), the in-overlay sign-in phases, and the click-through
  decision (a card with buttons takes the mouse). Unit tested directly.
- `src/backend.rs` — `FrameSink`/`AppSink` (parse + route inbound frames + fold
  them into the overlay state) and `Backend` (the outbound connection,
  implemented for `RealtimeHandle`) plus `DevReplayBackend`.
- `src/mapping.rs` — pure wire-format mappings (config → `config.update`,
  file → `profile.set`, `WorkspaceDelta` → `workspace.sync`, screenshot frames,
  account URLs) with unit tests, and the single-flight capture gate.
- `src/session.rs` — the live session: login supervision, the realtime
  connection and event loop, the sticky session setup, voice and dictation
  capture, automatic screenshots and the camera button (both via
  `spawn_capture`), and the overlay state updates for the connection,
  listening, sign-in and capture errors. It also serves the Code tab's project
  tree (`workspace_tree`, `open_project_file`) from the scanner's last synced
  file list, never a second scan.
- `src/layout.rs` — pure placement maths: the centred top overlay bounds,
  settings centring (unit tested).
- `src/shortcuts.rs` — the `[shortcuts]` global shortcuts. Each action maps to a
  `Command`: capture, reset, undo and project paging become frames; the rest act
  on the windows (`cycle_tabs` selects the next overlay tab).
- `src/action.rs` — parses the CLI's `--action` request and performs it on the
  running app (show/hide, listen/pause, clear, screenshot, settings).
- `src/windows.rs` — creates the overlay and settings windows, applies the
  stealth flags, recomputes the overlay bounds on every show (following the
  monitor under the cursor), keeps the click-through mode in step with the card
  shown, provides the production `TauriEmitter`, and creates the menu-bar tray
  icon (Show/Hide, Start/Stop listening, Settings, Account page, Quit).
- `src/commands.rs` — commands for both windows: config editing, account status,
  the device login (whose progress is published through the overlay state),
  notice accept, overlay retry/dismiss/toggle/clear, opening URLs and the
  Privacy & Security panes, quitting.
- `src/rates.rs` — the mode button's `GET /api/billing/rates` read (C7 v3),
  its five-minute cache and the silent empty fallback for older servers.
- `src/watcher.rs` — `notify` watcher: saving `config.toml` reloads and applies
  opacity, click-through, the idle hint and shortcuts live.
- `src/logging.rs` — `tracing` to `app.log` via `foxai_core::paths`.
- `ui/bridge.js` — the small `window.fclues` surface (`invoke`, `listen`,
  `copyToClipboard`) over Tauri's `window.__TAURI__` global.
- `ui/icons.js` — the Lucide icons (ISC, see `ui/vendor/lucide/LICENSE`)
  inlined so the pages need no network or build step; `ui/overlay.css` and
  `ui/settings-view.css` use only the tokens from `ui/theme.css`.

The markdown parser (`ui/markdown.js`, `ui/vendor/marked.min.js`), math
(`mathrender.js`), Mermaid (`ui/vendor/mermaid.min.js`) and the copied helpers
(`dom-helpers.js`, `focus-targets.js`) keep their license headers. The old
two-panel page (`llm-response.*`) and the diagram window (`diagram.*`) are gone:
the single overlay replaces both.

## Manual smoke checklist

1. `cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/sample-session.jsonl`
   - The overlay appears around 1 s in, centred near the top of the monitor
     under the cursor, and is click-through by default (`ui.click_through`).
   - "Heard" fills with the transcript (the partial line muted), "Say" streams
     and then shows the final answer.
   - The detail area appears with **Design** (Mermaid flowchart; node `C` gets
     the focus outline on `window.focus`), **Code** and **Notes**; each tab keeps
     its content and a dot marks the tabs that are not selected.
   - The panel is invisible in a screen recording / screenshot (content
     protection).
2. `cargo run -p foxai-app -- --replay crates/foxai-app/tests/fixtures/signed-out-session.jsonl`
   - The signed-out card appears and takes the mouse while it is shown; Sign in
     displays a user code, opens the browser and can be cancelled.
3. `cargo run -p foxai-app -- --settings`
   - The configuration is grouped into Account / Voice / Project / Shortcuts /
     Appearance; boolean settings are toggles that save immediately, and a save
     or load failure is shown inline and in the banner.
   - The Account section shows the signed-in email and balance, with Add credits
     and Sign out; signed out it has the device-flow Sign in.
4. With the app running, edit `~/.config/finalclues/config.toml` (or
   `FOXAI_CONFIG_DIR`) and confirm `ui.opacity`, `ui.click_through` and the
   shortcuts apply without a restart.
5. Press the `[shortcuts]` accelerators: `toggle_overlay` / `toggle_visibility`
   hide/show the overlay, `click_through` flips its click-through, `cycle_tabs`
   selects the next detail tab, `toggle_mode` (default `Ctrl+Alt+A`) switches the
   live meeting between Notes and Assist, `settings` opens settings,
   `screenshot`/`screenshot_continue` send `screenshot.add`, and `toggle_voice`
   starts/stops listening.
6. Launch `foxai-app` a second time: it focuses the existing instance instead
   of starting a new one (creating the overlay if the first instance was
   started with `--settings`); with `--settings` it opens the settings window.
7. The menu-bar tray icon offers Show/Hide overlay, Start/Stop listening (its
   label follows the voice state), Settings…, Account page and Quit.
8. On Home, **Quick meeting** starts a meeting in a hidden automatic series and
   **Series meeting** opens the in-window picker (choose or create a series,
   then start). Home, Settings and a saved meeting are solid; only the live
   meeting is translucent and click-through. **Save as series** on a quick
   meeting names its automatic series and makes it visible.

`tests/` run headless (no window is created). `tests/fixtures/sample-session.jsonl`
is a short realistic session (transcript, a streamed answer, and one primary
answer per tab: a Mermaid flowchart, code and notes);
`tests/fixtures/signed-out-session.jsonl` drives the signed-out card.

Icons under `icons/` are the FinalClues app icons.
