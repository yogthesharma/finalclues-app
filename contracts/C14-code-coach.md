# C14 — Code coach (v1)

During a coding session the assistant watches the user's project and screen
and **tells** the user what is wrong and what to do next. It never edits
files, never runs commands, never writes to the project. Between fox-app
(project detection, local read-only scanning, screen change detection) and
fox-realtime (the coach). Extends C3 (workspace sync, screen capture).

## Principles

- **Read-only, always.** The app reads files and git state; the server only
  receives copies. No tool, frame or prompt can write to disk or execute.
- **Proactive, not chatty.** The coach speaks when something new is worth
  saying: a bug in what was just written, an error on screen, a missed
  requirement, a better next step. It remembers what it already said and
  stays quiet otherwise.
- **Works without access.** With no project connected it still coaches from
  the conversation and screenshots: commands to run, files to create, code to
  type.

## 1. Finding the project (fox-app)

Candidates, best first:

1. The folder in the frontmost editor window title. VS Code, Cursor and
   Windsurf: `<file> — <folder> — <app>` (also `[folder]` variants); JetBrains:
   `<project> – <file>`; Xcode: `<project> — <file>`. The folder name is
   resolved to a path through the editor's recent-folders list (VS Code-family
   `storage.json` / `state.vscdb` `history.recentlyOpenedPathsList`,
   JetBrains `recentProjects.xml`).
2. The Series' remembered folder (`project.rs`, unchanged; still wins over
   detection when it exists).
3. A path or folder name the server reports seeing on screen
   (`project.hint`, below).

Detection runs every 4 s during a meeting (window title only; no screen
capture). When it finds a folder that is not connected, the overlay shows one
prompt per folder per meeting: **"Connect api-server? Read-only."** — Connect
/ Not now. Connect uses the existing consent and `workspace.sync` path; the
choice is remembered for the Series. A folder is never connected without that
click (or the Series memory).

## 2. Status chip (fox-app overlay)

Always visible in the meeting header while a coding view or coach note is on
screen:

| State | Text |
|---|---|
| connected | "Project: api-server · read-only" (click: disconnect, change folder) |
| detected, not connected | "api-server found · Connect" |
| none | "No project access · guidance only" |

## 3. Workspace sync additions (C3)

`workspace.sync` is unchanged; two additions from the app:

```json
{"type": "workspace.git", "id": "…", "branch": "main", "head": "a1b2c3d",
 "status": [{"path": "src/app.py", "state": "modified"}],
 "diff": "…unified diff against HEAD, ≤ 60 KB…"}
```

Sent with `workspace.sync` on connect and whenever the working tree diff
changes (debounced 2 s). Read with `git status --porcelain=v2` and
`git diff HEAD` run by the app as read-only commands; a folder that is not a
git repository sends no `workspace.git`.

```json
{"type": "workspace.active_file", "id": "…", "path": "src/app.py", "line": 42}
```

The file the editor shows, when the window title names it (line only when
known). Sent on change.

Server → client:

```json
{"type": "project.hint", "name": "api-server", "path": "/Users/…/api-server"}
```

The server saw a project name or path on screen; the app uses it as
candidate 3. `path` is optional.

## 4. Coach tools (fox-realtime)

The coach agent gets read-only tools over the synced copy (no tool reaches
the user's machine):

| Tool | Returns |
|---|---|
| `search_project(query, glob?)` | up to 20 matching lines with path:line |
| `read_file(path, start?, end?)` | file text (≤ 400 lines per call) |
| `project_diff()` | changes since the coach's last review: per-file unified diff computed server-side from synced snapshots |
| `git_status()` / `git_diff(path?)` | from the latest `workspace.git` |
| `active_file()` | path and line from `workspace.active_file` |
| `look_at_screen(reason)` | requests a fresh frame (section 6); the result arrives as an image on the next step |

At most 6 tool calls per coach run, within a 12 s budget.

## 5. Proactive review

Triggers (any):

- **Edits settled:** synced files changed and then 6 s passed with no further
  change.
- **Error on screen:** the screen change detector fires and the frame shows an
  error, failing test or stack trace (decided by the coach model on the frame).
- **Asked:** the user says or types a request to the assistant (C3 voice turn
  labelled candidate and passing the instruction gate, or `chat.ask`).

At most one proactive run every 20 s; asked runs are never throttled.

Output: a coach note.

```json
{"type": "coach.note", "id": "n7", "turn_id": "…", "severity": "bug",
 "title": "Off-by-one in pagination", "path": "src/api/list.py", "line": 58,
 "markdown": "**What's wrong:** …\n**Do next:** …\n```bash\npytest tests/test_list.py\n```"}
```

| Field | Notes |
|---|---|
| `severity` | `bug` \| `error` (something on screen failed) \| `next` (next step) \| `tip` |
| `title` | ≤ 70 chars |
| `path`, `line` | optional location |
| `markdown` | ≤ 120 words: what is wrong, why, what to do, and a command or code snippet to type when it helps |

`{"type": "coach.resolved", "id": "n7"}` when the coach sees the issue was
fixed (the user did it; the coach never does). The server keeps every note of
the session with a fingerprint (path + title) and does not repeat a note that
is open or was resolved unless the code regressed.

The overlay shows notes in the Code tab as a stack, newest first, with the
severity colour; resolved notes collapse. The Say panel is not used for coach
notes unless the user asked by voice.

## 6. Screen as a tool

- fox-app computes a cheap on-device change score every second during a
  meeting: a downscaled (e.g. 64×40) grayscale frame of the frontmost window
  compared with the last sent frame. Frames never leave the device for this.
- When the score exceeds a threshold during coding (a project is connected or
  the code tab is active), or the coach calls `look_at_screen`, the app sends
  a capture as today (`screenshot.add`, with a new `source: "auto_coach"` so
  the server does not treat it as a question).
- Auto captures for coaching are limited to one every 8 s and 120 per hour.
  The interviewer-only `look_at_screen` rule and its fixed cooldown are
  replaced by this.
- The existing capture settings (pause capture, excluded apps) are respected.

## Telemetry (C11)

`coach_note` (severity, has_location), `project_connected` (source:
`editor` / `series` / `screen` / `manual`), `coach_screen_capture` (trigger).
Never paths, titles or code.

## Privacy

The privacy policy already covers the read-only project copy (0.1.7);
add: git status and diff of the connected folder are sent the same way, and
the on-device change detection never uploads frames by itself.

## Not in v1

Applying fixes, running tests or commands, language-server diagnostics,
terminals other than what is visible on screen.
