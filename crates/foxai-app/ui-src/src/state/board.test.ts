import { describe, expect, it } from "vitest";

import {
  activeBoard,
  applyActive,
  applyFocusLocal,
  applyOps,
  applySnapshot,
  EMPTY_BOARD_STATE,
  groupMemberIds,
  normalizeBoard,
  type Board,
} from "./board";

const SNAPSHOT = {
  active: "b1",
  boards: [
    {
      id: "b1",
      title: "URL shortener",
      created_ms: 1,
      focus: "api",
      blocks: [
        { id: "api", title: "API", kind: "service", notes: "- validates", order: 1 },
        { id: "db", title: "Postgres", kind: "store", order: 2, group: "data" },
        {
          id: "api-detail",
          title: "Handler",
          kind: "detail",
          parent: "api",
          order: 3,
          diagram: "flowchart TD\n A-->B",
        },
      ],
      links: [{ id: "l1", from: "api", to: "db", label: "writes" }],
      groups: [{ id: "data", title: "Data layer" }],
    },
    { id: "b2", title: "Chat app", created_ms: 2, blocks: [], links: [], groups: [] },
  ],
};

describe("board snapshot", () => {
  it("replaces the local boards and keeps the active one", () => {
    const state = applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT);
    expect(state.boards).toHaveLength(2);
    expect(state.active).toBe("b1");
    const board = activeBoard(state) as Board;
    expect(board.title).toBe("URL shortener");
    expect(board.blocks.map((block) => block.id)).toEqual(["api", "db", "api-detail"]);
    expect(board.blocks[2].parent).toBe("api");
    expect(board.links[0].label).toBe("writes");
    expect(board.groups[0].title).toBe("Data layer");
    expect(board.focus).toBe("api");
  });

  it("falls back to the newest board when the active id is unknown", () => {
    const state = applySnapshot(EMPTY_BOARD_STATE, { ...SNAPSHOT, active: "missing" });
    expect(state.active).toBe("b2");
    expect(activeBoard(state)?.id).toBe("b2");
  });

  it("keeps no board active after an archive (explicit empty active id)", () => {
    const state = applySnapshot(EMPTY_BOARD_STATE, { ...SNAPSHOT, active: "" });
    expect(state.active).toBe("");
    expect(state.boards).toHaveLength(2);
    expect(activeBoard(state)).toBeNull();
    // Selecting one still works from the board tabs.
    expect(applyActive(state, "b1").active).toBe("b1");
  });

  it("tolerates a malformed snapshot", () => {
    expect(applySnapshot(EMPTY_BOARD_STATE, undefined)).toEqual(EMPTY_BOARD_STATE);
    expect(applySnapshot(EMPTY_BOARD_STATE, { boards: "nope" })).toEqual(EMPTY_BOARD_STATE);
    expect(normalizeBoard({ title: "no id" })).toBeNull();
    const board = normalizeBoard({
      id: "b9",
      blocks: [{ title: "no id" }],
      links: [{ from: "a" }],
      groups: [{ id: "g" }],
    });
    expect(board?.blocks).toEqual([]);
    expect(board?.links).toEqual([]);
    expect(board?.groups).toEqual([]);
  });

  it("a snapshot replaces blocks added by earlier ops", () => {
    let state = applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT);
    state = applyOps(state, {
      board: "b1",
      ops: [{ op: "add_block", id: "cache", title: "Redis", kind: "store", order: 4 }],
    });
    expect(activeBoard(state)?.blocks).toHaveLength(4);
    state = applySnapshot(state, SNAPSHOT);
    expect(activeBoard(state)?.blocks).toHaveLength(3);
  });
});

describe("board ops", () => {
  function base(): ReturnType<typeof applySnapshot> {
    return applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT);
  }

  it("adds a block with the server id and order", () => {
    const state = applyOps(base(), {
      board: "b1",
      turn_id: "t1",
      ops: [{ op: "add_block", id: "cache", title: "Redis", kind: "store", order: 4 }],
    });
    const block = activeBoard(state)?.blocks.find((entry) => entry.id === "cache");
    expect(block).toMatchObject({ title: "Redis", kind: "store", order: 4 });
  });

  it("updates a block in place and replaces its notes", () => {
    const state = applyOps(base(), {
      board: "b1",
      ops: [
        {
          op: "update_block",
          id: "api",
          title: "API gateway",
          notes: "- rate limits",
          kind: "service",
        },
      ],
    });
    const block = activeBoard(state)?.blocks.find((entry) => entry.id === "api");
    expect(block?.title).toBe("API gateway");
    expect(block?.notes).toBe("- rate limits");
  });

  it("links, relabels duplicate links and unlinks", () => {
    let state = applyOps(base(), {
      board: "b1",
      ops: [{ op: "link", from: "api", to: "db", label: "reads" }],
    });
    expect(activeBoard(state)?.links).toHaveLength(1);
    expect(activeBoard(state)?.links[0].label).toBe("reads");

    state = applyOps(state, {
      board: "b1",
      ops: [{ op: "link", from: "db", to: "api", label: "cache miss" }],
    });
    expect(activeBoard(state)?.links).toHaveLength(2);

    state = applyOps(state, { board: "b1", ops: [{ op: "unlink", id: "l1" }] });
    expect(activeBoard(state)?.links.map((link) => link.id)).toEqual(["db->api"]);
  });

  it("groups blocks and keeps a group's members stable", () => {
    const state = applyOps(base(), {
      board: "b1",
      ops: [{ op: "group", id: "read", title: "Read path", blocks: ["api", "api-detail"] }],
    });
    const board = activeBoard(state) as Board;
    expect(board.groups.map((group) => group.id)).toContain("read");
    expect(groupMemberIds(board, "read")).toEqual(["api", "api-detail"]);
    expect(groupMemberIds(board, "data")).toEqual(["db"]);
  });

  it("focuses and removes blocks, dropping their links", () => {
    let state = applyOps(base(), { board: "b1", ops: [{ op: "focus", id: "db" }] });
    expect(activeBoard(state)?.focus).toBe("db");

    state = applyOps(state, { board: "b1", ops: [{ op: "remove_block", id: "db" }] });
    const board = activeBoard(state) as Board;
    expect(board.blocks.map((block) => block.id)).toEqual(["api", "api-detail"]);
    expect(board.links).toEqual([]);
  });

  it("creates and activates a new board", () => {
    const state = applyOps(base(), {
      board: "b1",
      ops: [{ op: "new_board", id: "b3", title: "Search" }],
    });
    expect(state.boards).toHaveLength(3);
    expect(state.active).toBe("b3");
    expect(activeBoard(state)?.title).toBe("Search");
    expect(activeBoard(state)?.blocks).toEqual([]);
  });

  it("ignores operations for an unknown board or an unknown op", () => {
    const before = base();
    const after = applyOps(before, { board: "missing", ops: [{ op: "focus", id: "db" }] });
    expect(after).toEqual(before);
    const unknown = applyOps(before, { board: "b1", ops: [{ op: "future_op" }] });
    expect(unknown).toEqual(before);
  });

  it("applies a batch in order", () => {
    const state = applyOps(base(), {
      board: "b1",
      ops: [
        { op: "add_block", id: "cache", title: "Redis", kind: "store", order: 4 },
        { op: "link", from: "api", to: "cache", label: "cache miss" },
        { op: "focus", id: "cache" },
      ],
    });
    expect(activeBoard(state)?.links.map((link) => link.label)).toContain("cache miss");
    expect(activeBoard(state)?.focus).toBe("cache");
  });
});

describe("board active and local focus", () => {
  it("only selects a board that exists", () => {
    const state = applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT);
    expect(applyActive(state, "b2").active).toBe("b2");
    expect(applyActive(state, "missing").active).toBe("b1");
  });

  it("moves the local focus without touching other boards", () => {
    const state = applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT);
    const focused = applyFocusLocal(state, "b1", "db");
    expect(focused.boards.find((board) => board.id === "b1")?.focus).toBe("db");
    expect(focused.boards.find((board) => board.id === "b2")?.focus).toBe("");
    expect(applyFocusLocal(focused, "b1", "").boards[0].focus).toBe("");
  });
});
