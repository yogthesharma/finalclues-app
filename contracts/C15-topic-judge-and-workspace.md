# C15 — Topic judge, panel history, camera and project tree (v1)

Extends C3, C13 and C14. Between fox-realtime and fox-app.

## 1. Topic judge (fox-realtime)

A separate small agent answers one question for every answered live turn
while the left panel has content: does this turn **continue** the current
topic, **switch** to a new one, or is it a quick **aside**?

- Input: the panel's current topic (title, view, for a board the block titles,
  for code the title and first lines), the last 6 turns, and the new turn.
- Output, strict JSON: `{"decision": "continue" | "switch" | "aside",
  "confidence": 0..1}`. Cheap router model, run **in parallel** with the
  router; it never delays the spoken answer. Budget 2 s; on timeout or bad
  JSON the decision is `continue`.
- Examples. continue: "how would you scale the write path" during a URL
  shortener design. switch: "ok let's move on, reverse a linked list" after a
  system design; "tell me about a time you disagreed with your manager" after
  a coding problem, when the interviewer is moving to the next part. aside:
  "can you hear me", "take your time", "one quick question about your notice
  period" in the middle of a design.
- Policy:
  - `switch` with confidence >= 0.70: the current panel content is
    **archived** and the panel is cleared before the router fills it for the
    new turn. Nothing is deleted.
  - `aside`: the panel is left untouched and the turn is answered in the Say
    panel only (the router's panel action is forced to `answer`).
  - `continue`: unchanged behaviour, except that the router's `topic_shift`
    no longer replaces the panel on its own; only the judge's `switch` does.
- The judge replaces `topic_shift` as the replace signal. The router keeps
  emitting `topic_shift` for logging.

### Archive

The server keeps up to 10 archived panel items per session, newest first:
`{"id": "a3", "title": "URL shortener", "view": "board" | "code" |
"project" | "intro" | "story" | "qa", "turn_id": "…"}` plus the content
needed to restore it (board id, or the window markdown and pages).
Boards stay in the board list (C13); archiving a board makes no board active.

### Frames

Server → client:

| Frame | Fields |
|---|---|
| `panel.clear` | `reason` (`"switch"`), `archived` (the archive item above, or null) |
| `panel.history` | `items` (the full archive list) — on connect/resume and after every change |

Client → server:

| Frame | Fields |
|---|---|
| `panel.restore` | `id`, `item` — makes the archived item the current panel again (board: `board.active` + `board.snapshot`; window: `window.start` + `window.done`). The item it replaces is archived in turn. |

Clients without the `"panel_history"` hello feature get no `panel.*` frames;
for them a switch sends `window.close` for `primary` as today.

## 2. Camera (fox-app)

A camera button is always visible in the live meeting header. It takes a
screenshot now, through the same path as the screenshot shortcut (`mode:
"new"`, a candidate turn: always answered from the screen). It shows a spinner
while capturing and a short error when Screen Recording is not allowed. The
tooltip names the shortcut.

## 3. Project tree (fox-app)

While a project is connected (C14), the Code tab gets a **Project** view next
to the coach notes:

- The folder tree from the files the app already syncs (`workspace.sync`
  rules), directories collapsible, the editor's active file marked.
- Files named in coach notes or in the current answer/code panel (matched
  against the tree's paths, also by unique file name) are highlighted with the
  line when known and a one-line reason ("add the null check here"). Clicking
  one shows its notes; a small "Open" action opens it in the editor with a
  `vscode://file/<abs path>:<line>` (or the detected editor's) URL. Nothing
  is ever written.
- A **Commands** strip lists shell commands from coach notes and code answers
  (fenced `bash`/`sh`/`shell`/`zsh` blocks and `$ `-prefixed lines), newest
  first, each with a copy button.

The server helps by naming locations: when a project is connected, the
answer, board and coach prompts tell the model to name the exact file path
(relative to the project) and line or function for every change it suggests,
and to put commands in fenced `bash` blocks.

## 4. Overlay polish (fox-app)

- Every inner surface (board cards, groups, detail diagrams, Mermaid
  backgrounds, code blocks, coach notes, project tree) takes its background
  from the panel transparency variables, so the whole overlay fades
  together with the transparency setting and the rest state.
- Clicks: the overlay window accepts the first click
  (`accept_first_mouse`), clickable regions are padded by 6 px and re-sent
  immediately after any layout change (tab switch, board change), and every
  tab-like control has a hit area of at least 28 px.

## Telemetry (C11)

`topic_judged` (decision, confidence bucket, acted) from fox-realtime;
`manual_capture` (source: `camera_button`) and `project_tree_opened` from
fox-app.
