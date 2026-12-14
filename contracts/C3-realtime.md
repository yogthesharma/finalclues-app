# C3 — fox-app ↔ fox-realtime connection (v3)

The existing backend protocol (`docs/protocol.md` in fox-realtime) carried over
a network connection. This file lists only what changes. Every frame type and
field not mentioned here keeps its current meaning.

## Connection

- URL: `wss://rt.finalclues.com/ws`. No token in the URL.
- One WebSocket per running app. A second connection for the same device
  replaces the first (old one closed with `4409`).
- Text frames: JSON with `type` (unchanged). Binary frames: audio (below).
- WebSocket ping every 20 s from the server; the client treats 45 s without
  any frame as a dead connection.
- Per-message deflate on.

## Handshake

The first frame from the client must be `hello`, within 10 s of connecting:

```json
{"type": "hello", "token": "<access token>", "client": "fox-app/0.1.0",
 "platform": "macos-arm64", "resume": null}
```

`resume`: `null`, or the `session_id` from an earlier `hello.ok` (see Resume).
Optional `analytics` (bool, default true): see C11.

Server checks, in order:

| Check | Fails with `hello.error` code |
|---|---|
| token valid (C1) | `auth` |
| client version ≥ server's minimum | `upgrade` (`message` holds the minimum version) |
| `ver` ≥ current notice version (C5) | `notice` |
| `plan` is not `none` | `plan` |
| `mins_left` is not `0` | `limit` |

Reply on success:
```json
{"type": "hello.ok", "session_id": "s_…", "resumed": false,
 "server_version": "0.1.0", "mins_left": 512, "token_expires_at": 1796000000}
```

On failure the server sends `{"type": "hello.error", "code": "…", "message": "…"}`
and closes with `4401` (`auth`), `4426` (`upgrade`), `4403` (`notice`, `plan`,
`limit`). Any frame before `hello.ok` other than `hello` closes with `4400`.

### Token renewal on a live connection

Before the access token expires the client sends
`{"type": "auth.refresh", "token": "<new access token>"}`; reply `ack`-style
`{"type": "auth.ok", "token_expires_at": …}` or `hello.error` + close as above.
A connection whose token expired more than 60 s ago is closed with `4401`.
A revoked device or user (C8 §4) is closed at once with `4401`, message
`"This device was signed out."`; the client then clears its tokens and does
not refresh.

## Removed from the client side

- `config.update` no longer accepts secrets or local paths. The server
  **ignores and logs** these keys: `openrouter_api_key`, `deepgram_api_key`,
  `elevenlabs_api_key`, `resume_path`, `profile_path`, `workspace_dir`,
  `model`, `fallback_model`, `provider_sort`, `stt_provider`, `stt_model`,
  `elevenlabs_stt_model`, `deepgram_flux_model`. Provider keys and model choice
  come from server configuration only.
- Still accepted: `reasoning`, `first_token_timeout_ms`, `capture_mic`,
  `programming_language`, `elevenlabs_vad_silence_secs`,
  `deepgram_eot_threshold`, `deepgram_eager_eot_threshold`,
  `deepgram_eot_timeout_ms`, `stt_keyterms`, `auto_screenshot`, `answer_style`.
- `answer_style`: how the spoken answer is shaped, `"bullets"` (short points,
  the default) or `"paragraph"` (plain prose). The client re-sends
  `config.update` when the setting changes mid-meeting, and renders either shape
  as markdown, so a paragraph arrives without `-` bullets.
- The local token, `FOXAI_READY` line and parent-pipe startup no longer apply.

## Audio (binary frames)

The server no longer starts `macos-audio-tap`; fox-app captures and streams.

Frame layout:

| Bytes | Content |
|---|---|
| 0 | channel: `0` = system audio (other side of the call), `1` = microphone |
| 1–4 | sequence number, uint32 big-endian, per channel, starting at 0 for each new `voice.start` / `dictation.start` |
| 5–1028 | 512 samples PCM16 little-endian, 16 kHz, mono (= 32 ms, the backend's `FRAME_BYTES`) |

- Exactly 1029 bytes per frame; anything else closes with `4400`.
- Send in real time (one frame per channel every 32 ms). The server's existing
  mixing/pacing (`PacedSource`) handles both channels; missing frames on one
  channel are filled with silence.
- Channel `1` is only sent when `capture_mic` is true, or during dictation.
- Audio is only accepted between `voice.start` and `voice.stop` (or
  `dictation.start` / `dictation.stop`); frames outside are dropped silently.
- The server never stores audio.

## Speech-to-text language

`voice.start` may carry a `language` field: an ISO-639-1 code (`en`, `hi`, `es`,
…) or `"auto"` to let the server detect the language. The field is optional;
when it is absent the server uses its default, `"en"`.

```json
{"type": "voice.start", "id": "…", "language": "hi"}
```

## Answer confidence

The server sends an optional `confidence: "low"` field on the first
`chat.answer.delta` of a turn and on its `chat.answer.done`:

```json
{"type": "chat.answer.done", "turn_id": "t_…", "text": "…", "model": "…",
 "used_fallback": false, "latency_ms": 740, "confidence": "low"}
```

- `confidence` is `"low"` when the model is not confident in the answer. The
  field is **omitted** on a confident answer, so an older client is unaffected.
- How the server knows: the answer prompt asks the model to start an unsure
  answer with the exact marker line `[unsure]`. The server holds back the first
  characters until it can tell (the marker may arrive split across deltas),
  strips the marker from `delta`/`text`, and strips it from what it saves to C9
  meeting events. `[unsure]` anywhere but the very start is ordinary text.
- The client also accepts the field on `chat.reply.done` and `window.done`
  (the server does not send it there yet).
- A low-confidence answer must be shown as **"Not sure — double-check"** rather
  than sounding certain, and the flag is stored on that turn's saved answer.
- Defence in depth: if an answer's text still starts with an `[unsure]` line
  (an older server), the client strips it and treats the answer as low
  confidence.

## Profile and résumé (replace `resume_path` / `profile_path`)

```json
{"type": "profile.set", "id": "…", "kind": "resume",
 "filename": "resume.pdf", "mime_type": "application/pdf", "data_b64": "…"}
```

- `kind`: `resume` or `profile`. Same file types as today (`.pdf`, `.md`,
  `.txt`; profile also `.json`). Max 2 MB decoded → `job.error` `bad_request`.
- Reply `ack`. Kept in memory for the session only (and across a resume);
  fox-app re-sends it on every new session.
- `{"type": "profile.clear", "id": "…", "kind": "resume"}` removes it.

## Workspace sync (replaces `workspace_dir`)

fox-app scans the user's chosen folder locally with the same rules as today's
`workspace.py` (`SOURCE_EXTENSIONS`, `SOURCE_NAMES`, `SKIP_DIRS`,
`MAX_FILE_BYTES` 200 KB, `MAX_FILES` 400, `MAX_TOTAL_BYTES` 3 MB) and sends
changes; the server keeps an in-memory workspace with the same `files()`,
`recent(n)` and `mtime(path)` interface.

```json
{"type": "workspace.sync", "id": "…", "full": true,
 "root_name": "my-project", "source": "detected",
 "upsert": [{"path": "src/app.py", "text": "…", "mtime": 1796000000.123}],
 "delete": []}
```

- `full: true` replaces the whole workspace (sent on connect, resume and
  folder change); `full: false` applies `upsert` / `delete` only.
- `path`: relative, POSIX separators, no `..`, no leading `/`.
- `root_name` (v3, optional): the folder name only (never the full path), so
  the server can choose codebase mode without learning a local path. Empty when
  unknown.
- `source` (v3, optional): `manual` (the `project.workspace_dir` override),
  `series` (remembered for the current Series) or `detected` (found by project
  detection for this call). Unknown values must be treated as absent.
- Scan once a second; send only when something changed.
- `{"type": "workspace.clear", "id": "…"}` turns project mode's folder off.
- Server enforces the same limits and answers `job.error` `bad_request` if exceeded.
- The client applies its safety filter (root and nested `.gitignore` plus a
  built-in secret list) to every path, whether the folder was chosen manually
  or detected.

## Resume after a dropped connection

- The server keeps a disconnected session's state (screenshot thread, turn
  history, panels, profile, workspace) for **60 s**.
- The client reconnects with backoff (0.5 s, 1 s, 2 s, 4 s, then every 5 s)
  and sends `hello` with `resume: "<session_id>"`.
- Within 60 s: `hello.ok` with `resumed: true`; voice continues (client
  starts new sequence numbers with a fresh `voice.start`).
- After 60 s, or on another server machine: `hello.ok` with `resumed: false`
  and a new `session_id`; the client re-sends `config.update`, `profile.set`
  and `workspace.sync`.
- Frames the server would have sent while disconnected are dropped; the
  client re-renders from the next frames.

## Close codes

| Code | Meaning | Client action |
|---|---|---|
| `1000` | normal | — |
| `1001` / `1006` / `1011` | going away, network drop, server error | reconnect with resume |
| `4400` | protocol error | log, reconnect without resume |
| `4401` | auth | refresh token, reconnect; if refresh fails, ask for `finalclues login` |
| `4403` | notice / plan / limit | show the reason; no automatic reconnect |
| `4409` | replaced by another connection of this device | do not reconnect |
| `4426` | client too old | tell the user to run `finalclues update` |

## Session end

When the connection closes and the 60 s resume window passes, the server ends
the session and sends the usage report (C4).
