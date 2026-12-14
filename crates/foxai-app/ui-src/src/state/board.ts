/**
 * The design board (C13) as the overlay keeps it.
 *
 * The server is the source of truth: a `board.snapshot` replaces every board,
 * `board.ops` applies one validated batch incrementally and `board.active`
 * names the board a tab click selected. Nothing here is sent anywhere except
 * the user's `board.select` / `board.focus` choices, which the Rust session maps
 * to client frames.
 */

export type BlockKind =
  | "service"
  | "store"
  | "queue"
  | "client"
  | "external"
  | "note"
  | "detail";

export const BLOCK_KINDS: BlockKind[] = [
  "service",
  "store",
  "queue",
  "client",
  "external",
  "note",
  "detail",
];

export interface BoardBlock {
  id: string;
  title: string;
  kind: BlockKind;
  notes: string;
  diagram: string;
  /** The block a `detail` block zooms into. */
  parent: string | null;
  group: string | null;
  order: number;
}

export interface BoardLink {
  id: string;
  from: string;
  to: string;
  label: string;
}

export interface BoardGroup {
  id: string;
  title: string;
}

export interface Board {
  id: string;
  title: string;
  createdMs: number;
  blocks: BoardBlock[];
  links: BoardLink[];
  groups: BoardGroup[];
  /** Focused block id, empty for none. */
  focus: string;
}

export interface BoardState {
  boards: Board[];
  active: string;
}

/** `board.snapshot` payload. */
export interface BoardSnapshotPayload {
  boards?: unknown;
  active?: unknown;
}

/** `board.ops` payload. */
export interface BoardOpsPayload {
  board?: unknown;
  turn_id?: unknown;
  ops?: unknown;
}

export const EMPTY_BOARD_STATE: BoardState = { boards: [], active: "" };

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function kindOf(value: unknown): BlockKind {
  const kind = text(value).toLowerCase();
  return (BLOCK_KINDS as string[]).includes(kind) ? (kind as BlockKind) : "service";
}

function orderOf(value: unknown, fallback: number): number {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : fallback;
}

function normalizeBlock(raw: unknown, index: number): BoardBlock | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const id = text(record.id);
  if (!id) return null;
  return {
    id,
    title: text(record.title),
    kind: kindOf(record.kind),
    notes: text(record.notes),
    diagram: text(record.diagram),
    parent: text(record.parent) || null,
    group: text(record.group) || null,
    order: orderOf(record.order, index),
  };
}

function normalizeLink(raw: unknown): BoardLink | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const from = text(record.from);
  const to = text(record.to);
  if (!from || !to) return null;
  return {
    id: text(record.id) || `${from}->${to}`,
    from,
    to,
    label: text(record.label),
  };
}

function normalizeGroup(raw: unknown, index: number): BoardGroup | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const title = text(record.title);
  if (!title) return null;
  return { id: text(record.id) || `group-${index}`, title };
}

/** Normalize one board from the server (tolerant of missing fields). */
export function normalizeBoard(raw: unknown, index = 0): Board | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const id = text(record.id);
  if (!id) return null;
  const blocks = Array.isArray(record.blocks)
    ? record.blocks
        .map((block, at) => normalizeBlock(block, at))
        .filter((block): block is BoardBlock => block !== null)
    : [];
  const links = Array.isArray(record.links)
    ? record.links
        .map((link) => normalizeLink(link))
        .filter((link): link is BoardLink => link !== null)
    : [];
  const groups = Array.isArray(record.groups)
    ? record.groups
        .map((group, at) => normalizeGroup(group, at))
        .filter((group): group is BoardGroup => group !== null)
    : [];
  return {
    id,
    title: text(record.title) || `Board ${index + 1}`,
    createdMs: orderOf(record.created_ms, index),
    blocks,
    links,
    groups,
    focus: text(record.focus),
  };
}

/** Replace the local boards with a `board.snapshot`. */
export function applySnapshot(
  _state: BoardState,
  payload: BoardSnapshotPayload | undefined,
): BoardState {
  const boards = Array.isArray(payload?.boards)
    ? payload.boards
        .map((board, index) => normalizeBoard(board, index))
        .filter((board): board is Board => board !== null)
    : [];
  const requested = text(payload?.active);
  const explicitEmpty = requested === "" && payload !== undefined && payload !== null;
  const active = boards.some((board) => board.id === requested)
    ? requested
    : explicitEmpty
      ? ""
      : (boards.at(-1)?.id ?? "");
  return { boards, active };
}

/** Select a board locally (the server confirms with `board.active`). */
export function applyActive(state: BoardState, active: string): BoardState {
  if (active === "") return { ...state, active: "" };
  if (!state.boards.some((board) => board.id === active)) return state;
  return { ...state, active };
}

/** Set (or clear) the focused block of the active board. */
export function applyFocusLocal(state: BoardState, board: string, block: string): BoardState {
  return {
    ...state,
    boards: state.boards.map((entry) =>
      entry.id === board ? { ...entry, focus: block } : entry,
    ),
  };
}

function nextOrder(board: Board): number {
  return board.blocks.reduce((max, block) => Math.max(max, block.order), 0) + 1;
}

function addBlock(board: Board, raw: Record<string, unknown>): Board {
  const id = text(raw.id);
  if (!id) return board;
  const block = normalizeBlock(raw, board.blocks.length);
  if (!block) return board;
  const existing = board.blocks.findIndex((entry) => entry.id === id);
  // `add_block` is never a duplicate; if the server re-sends one, replace it.
  const blocks =
    existing === -1
      ? [...board.blocks, { ...block, order: block.order || nextOrder(board) }]
      : board.blocks.map((entry) => (entry.id === id ? block : entry));
  return { ...board, blocks };
}

function updateBlock(board: Board, raw: Record<string, unknown>): Board {
  const id = text(raw.id);
  const existing = board.blocks.find((entry) => entry.id === id);
  if (!existing) return board;
  const patch: Partial<BoardBlock> = {};
  if (typeof raw.title === "string") patch.title = raw.title;
  if (typeof raw.notes === "string") patch.notes = raw.notes;
  if (typeof raw.diagram === "string") patch.diagram = raw.diagram;
  if (typeof raw.kind === "string") patch.kind = kindOf(raw.kind);
  if (typeof raw.group === "string") patch.group = raw.group || null;
  return {
    ...board,
    blocks: board.blocks.map((entry) =>
      entry.id === id ? { ...entry, ...patch } : entry,
    ),
  };
}

function addLink(board: Board, raw: Record<string, unknown>): Board {
  const from = text(raw.from);
  const to = text(raw.to);
  if (!from || !to) return board;
  const label = text(raw.label);
  const id = text(raw.id) || `${from}->${to}`;
  const existing = board.links.findIndex(
    (link) => (link.from === from && link.to === to) || link.id === id,
  );
  if (existing !== -1) {
    return {
      ...board,
      links: board.links.map((link, index) =>
        index === existing ? { ...link, label } : link,
      ),
    };
  }
  return { ...board, links: [...board.links, { id, from, to, label }] };
}

function removeLink(board: Board, raw: Record<string, unknown>): Board {
  const id = text(raw.id);
  if (!id) return board;
  return { ...board, links: board.links.filter((link) => link.id !== id) };
}

function addGroup(board: Board, raw: Record<string, unknown>): Board {
  const title = text(raw.title);
  if (!title) return board;
  const existing = board.groups.find(
    (group) => group.title.toLowerCase() === title.toLowerCase(),
  );
  const group = existing ?? {
    id: text(raw.id) || `group-${board.groups.length}`,
    title,
  };
  const groups = existing ? board.groups : [...board.groups, group];
  const members = Array.isArray(raw.blocks)
    ? raw.blocks.map(text).filter(Boolean)
    : [];
  const blocks = members.length
    ? board.blocks.map((block) =>
        members.includes(block.id) ? { ...block, group: group.id } : block,
      )
    : board.blocks;
  return { ...board, groups, blocks };
}

function removeBlock(board: Board, raw: Record<string, unknown>): Board {
  const id = text(raw.id);
  if (!id) return board;
  return {
    ...board,
    blocks: board.blocks.filter((block) => block.id !== id),
    links: board.links.filter((link) => link.from !== id && link.to !== id),
    focus: board.focus === id ? "" : board.focus,
  };
}

function focusBoard(board: Board, raw: Record<string, unknown>): Board {
  return { ...board, focus: text(raw.id) };
}

/** Apply one operation to the base board (pure, exported for the new_board case). */
function applyOperation(state: BoardState, boardId: string, raw: unknown): BoardState {
  if (!raw || typeof raw !== "object") return state;
  const record = raw as Record<string, unknown>;
  const op = text(record.op);
  if (op === "new_board") {
    const id = text(record.id);
    if (id && state.boards.some((board) => board.id === id)) {
      return { ...state, active: id };
    }
    const title = text(record.title);
    if (!id || !title) return state;
    const board: Board = {
      id,
      title,
      createdMs: orderOf(record.created_ms, state.boards.length),
      blocks: [],
      links: [],
      groups: [],
      focus: "",
    };
    return { boards: [...state.boards, board], active: id };
  }
  return {
    ...state,
    boards: state.boards.map((board) => {
      if (board.id !== boardId) return board;
      switch (op) {
        case "add_block":
          return addBlock(board, record);
        case "update_block":
          return updateBlock(board, record);
        case "link":
          return addLink(board, record);
        case "unlink":
          return removeLink(board, record);
        case "group":
          return addGroup(board, record);
        case "remove_block":
          return removeBlock(board, record);
        case "focus":
          return focusBoard(board, record);
        default:
          return board;
      }
    }),
  };
}

/** Apply a `board.ops` batch to its board. */
export function applyOps(
  state: BoardState,
  payload: BoardOpsPayload | undefined,
): BoardState {
  const boardId = text(payload?.board);
  if (!boardId) return state;
  const ops = Array.isArray(payload?.ops) ? payload.ops : [];
  return ops.reduce((next, op) => applyOperation(next, boardId, op), state);
}

/** The board the Design tab shows: the active one, else the newest. */
export function activeBoard(state: BoardState): Board | null {
  const active = state.boards.find((board) => board.id === state.active);
  if (active) return active;
  // An explicit empty active id means the server archived the board and made
  // no board active (C15 §1), so the tab stays empty instead of reviving the
  // newest board.
  if (state.active === "") return null;
  return state.boards.at(-1) ?? null;
}

/** The block ids a group draws a frame around. */
export function groupMemberIds(board: Board, groupId: string): string[] {
  return board.blocks
    .filter((block) => block.group === groupId)
    .sort((left, right) => left.order - right.order)
    .map((block) => block.id);
}
