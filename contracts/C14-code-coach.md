# C14 — Code coach (v1)

During a coding session the assistant watches the user's project and screen
and **tells** the user what is wrong, with the corrected code. It never edits
files, never runs commands, never writes to the project. Between fox-app
(project detection, local read-only scanning, screen change detection) and
fox-realtime (the coach). Extends C3 (workspace sync, screen capture).

## Principles

- **Read-only, always.** The app reads files and git state; the server only
  receives copies. No tool, frame or prompt can write to disk or execute.
- **Proactive, not chatty.** The coach speaks when something new is worth
  saying: a bug in what was just written or an error on screen. It never
  sends next steps or tips (v2, 2026-12-18): there is no time to read them in
  a live call. It remembers what it already said and stays quiet otherwise.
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

The server filters this payload with the same secret rule as `workspace.sync`
before it stores anything: status entries and whole per-file diff sections
(headers and hunks) for secret paths (`.env`, keys, credentials, secret
folders) are dropped. A `git_diff` call naming a secret path is refused, so a
credential file never reaches the model through git.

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

- **Edits settled:** synced files changed and then 4 s passed with no further
  change. Continuous typing never postpones the review for more than 20 s: 20 s
  after the first unreviewed change it runs anyway.
- **Error on screen:** the screen change detector fires and the frame shows an
  error, failing test or stack trace (decided by the coach model on the frame).
- **Asked:** the user says or types a request to the assistant (C3 voice turn
  labelled candidate and passing the instruction gate, or `chat.ask`).

At most one proactive run every 12 s; asked runs are never throttled.

**Trailing run (no lost triggers).** A proactive trigger that arrives while a
run is still in progress, or inside the 12 s window, is never dropped: the
server remembers it and schedules exactly one trailing run at the moment the
throttle ends (or the busy run finishes). Many edits coalesce into that single
run, and when more than one kind waits the most important one is kept:
`error` > `edits` (a deferred error review keeps the frame that showed it). A
closed coach (session end, meeting-mode change) schedules nothing.

**Review baseline.** The files the coach reviewed move forward only after a
review that really happened: a run that timed out, returned no JSON review
object or stopped on the 6-tool limit keeps the old baseline and replays its
trigger as one trailing run (still inside the 12 s throttle), so edits made
during that window stay "changed since your last review" instead of being
marked as seen. `workspace.clear`, or a `workspace.sync` whose `root_name`
differs from the current folder, resets the baseline and any deferred trigger:
the first review of a newly connected project is not a diff against the
previous one (which would report every file as added or deleted). A reset also
bumps a review generation: a run that started before it is discarded, writing
neither the baseline nor notes for the old project.

**Notes mode.** Switching the meeting to notes (a `meeting.mode` or a
`meeting.start` with `mode: "notes"`) stops the coach completely: the pending
debounce, any trailing replay and in-flight runs are cancelled, and no new run
starts while notes mode is on. Switching back to assist re-enables the same
coach.

**Out of credits.** When the session reaches its limit (C4 `status`
`plan`/`limit`), the coach stops: no new run is created, whether proactive or
asked, and queued or in-flight runs are stopped. Answering typed chat itself is
unchanged (C4: not limited in v1); it just no longer also spawns a coach
review.

**Progress.** Every edits review starts from what changed since the last one:
the changed paths with added/removed line counts and the `project_diff` text,
plus the conversation so the coach knows the task the interviewer set. If an open
note is fixed, the coach puts its id in `resolved`. Notes of any severity other
than `bug` or `error` are dropped by the server before they get an id. Notes
are sent before the resolves of the same review and the server only resolves
ids the client has actually received. A bug is reported as soon as it appears in
the change.

Output: a coach note.

```json
{"type": "coach.note", "id": "n7", "turn_id": "…", "severity": "bug",
 "title": "Off-by-one in pagination", "path": "src/api/list.py", "line": 58,
 "lang": "python", "code": "def page(rows, n):\n    return rows[n * SIZE:(n + 1) * SIZE]",
 "markdown": "Page + 1 skips the first row of every page."}
```

| Field | Notes |
|---|---|
| `severity` | `bug` \| `error` (something on screen failed). `next` and `tip` were removed in v2; clients ignore unknown severities |
| `title` | ≤ 70 chars |
| `path`, `line` | optional location |
| `code` | optional: the corrected version of the smallest complete unit (function, method or block) that contains the problem, ≤ 60 lines, no fences. Shown as code, never written to disk |
| `lang` | optional fence language of `code` (`[a-z0-9+#.-]`, ≤ 20 chars) |
| `markdown` | ≤ 25 words: one sentence on what was wrong |

`{"type": "coach.resolved", "id": "n7"}` when the coach sees the issue was
fixed (the user did it; the coach never does). The server keeps every note of
the session with a fingerprint (path + title) and does not repeat a note that
is open or was resolved unless the code regressed.

The overlay shows a note's `code` as a new version of a "fix" item for that
file in the Code tab (see the app's items view); a note without `code` shows as
one line. Resolved notes collapse. The Say panel is not used for coach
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
