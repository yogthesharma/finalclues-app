# C13 — Design board (v1)

The left panel's system-design view becomes a **board**: blocks and links that
the agent adds to over the conversation. Nothing on the board is replaced when
the discussion zooms into one component; the outer design stays and the detail
is added next to it. Between fox-realtime (owns the board, emits operations)
and fox-app (renders it). Extends C3; replaces the frozen `workflow` document
and its drill-down children (`windows/drilldown.py`, `window.focus`).

## Model

A session holds up to **6 boards**, each shown as a tab inside the Design tab.
The newest board is active unless the user picked another.

```json
{"id": "b1", "title": "URL shortener", "created_ms": 1796000000000,
 "blocks": [Block…], "links": [Link…], "groups": [Group…], "focus": "api"}
```

| Block field | Type | Notes |
|---|---|---|
| `id` | string ≤ 40, `[a-z0-9_-]` | stable for the board's life; chosen by the server |
| `title` | string ≤ 60 | |
| `kind` | `service` \| `store` \| `queue` \| `client` \| `external` \| `note` \| `detail` | `detail` is a zoomed-in breakdown of another block |
| `notes` | markdown ≤ 600 chars | short bullets: responsibility, key choices, numbers |
| `diagram` | Mermaid source ≤ 2,000 chars, optional | only for `detail` blocks (internal flow, schema, sequence) |
| `parent` | block id, optional | for `detail`: the block it zooms into |
| `group` | group id, optional | |
| `order` | int | layout hint: creation order, never reused |

| Link field | Notes |
|---|---|
| `id` | string |
| `from`, `to` | block ids |
| `label` | ≤ 40 chars, optional ("writes", "async", "cache miss") |

| Group field | Notes |
|---|---|
| `id`, `title` | a named area ("Read path", "Data layer"), drawn as a frame around its blocks |

Limits: 40 blocks, 80 links, 10 groups per board. When a board is full the
server starts a new board ("<title> (2)") rather than dropping anything.

## Operations

The board specialist returns a JSON list of operations instead of a whole
document. The server validates each, applies the valid ones in order, and
drops invalid ones (unknown ids, over limits) without failing the turn.

| `op` | Fields | Effect |
|---|---|---|
| `new_board` | `title` | a new board becomes active (a different system, not a zoom) |
| `add_block` | block fields except `id`/`order` | adds a block; server assigns `id` |
| `update_block` | `id`, any of `title`, `notes`, `diagram`, `kind`, `group` | edits in place; `notes` is replaced, so the model sends the full new notes |
| `link` | `from`, `to`, `label?` | adds a link (duplicate from/to pairs update the label) |
| `unlink` | `id` | removes one link (only when the conversation says the connection is wrong) |
| `group` | `title`, `blocks` (ids) | creates a group or adds blocks to an existing one with that title |
| `focus` | `id` or `""` | highlights a block; the overlay scrolls to it |
| `remove_block` | `id` | **only** when the user or interviewer explicitly asks to remove it |

Rules for the agent (prompt, enforced where possible):

- Zooming into a component is `add_block` with `kind: "detail"`, `parent` set,
  plus `focus` on it. The parent stays.
- New information about an existing component is `update_block`, never a new
  duplicate block (the specialist sees the board's block list with ids).
- When unsure where something belongs, add a `note` block.
- A different system ("now design a chat app") is `new_board`; old boards stay
  in their tabs.
- At most 6 operations per turn, so the board grows a step at a time.

The server keeps an **undo stack** per board (last 20 operation batches);
`window.undo` (C3, unchanged name) reverts the last batch on the active board.

## Frames (C3 additions)

Server → client:

| Frame | Fields |
|---|---|
| `board.snapshot` | `boards` (full list), `active` (board id) — on connect, resume, and after undo |
| `board.ops` | `board` (id), `turn_id`, `ops` (the applied operations, with server-assigned ids and `order`) |
| `board.active` | `board` (id) |

Client → server:

| Frame | Fields |
|---|---|
| `board.select` | `id`, `board` — the user picked a board tab; answered with `ack` and `board.active` |
| `board.focus` | `id`, `block` (or `""`) — the user clicked a block; the next turns treat it as the current topic |

`window.start/delta/done` keep working for the `code`, `project`, `intro` and
`story` views. The `workflow` view and `window.focus` are no longer sent once
the client says it supports boards: `hello` gains `features: ["board"]`. An
older client without the feature gets today's `workflow` document, rendered
from the active board (Mermaid flowchart of blocks and links) by the server.

## Rendering (fox-app)

- The Design tab shows board tabs (title, newest last) when there is more than
  one board.
- Layout: groups as frames; blocks as cards in a top-to-bottom flow by `order`
  inside their group, links drawn as arrows (an auto-layout library such as
  dagre/elk run on the client; positions are never sent over the wire).
  `detail` blocks sit next to their parent, connected by a dotted line, and
  show their Mermaid diagram.
- New or updated blocks fade in or flash once; nothing else moves more than
  the layout requires. Focused block: highlighted border, scrolled into view.
- Board state is kept per meeting by the client for display only; the server
  is the source of truth (`board.snapshot` replaces local state).

## Saved meetings

The final boards (JSON) are sent with the meeting's answers to fox-api in the
existing C9 ingest as an `answer` event with `kind: "board"` and the board
JSON as text, so a saved meeting shows its designs. No new endpoint.

## Telemetry (C11)

`board_updated` from fox-realtime per turn that applied operations: `ops`
(count), `blocks` (count after), `boards` (count). Never titles or notes.

## Not in v1

Dragging blocks by hand, editing block text in the overlay, exporting a board
as an image.
