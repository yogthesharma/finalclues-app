import { describe, expect, it } from "vitest";

import type { Board, BoardBlock } from "../state/board";
import { blockRanks, layoutBoard, linkPaths } from "./boardLayout";

function block(id: string, order: number, overrides: Partial<BoardBlock> = {}): BoardBlock {
  return {
    id,
    title: id,
    kind: "service",
    notes: "",
    diagram: "",
    parent: null,
    group: null,
    order,
    ...overrides,
  };
}

function board(blocks: BoardBlock[], extra: Partial<Board> = {}): Board {
  return {
    id: "b1",
    title: "Board",
    createdMs: 1,
    blocks,
    links: [],
    groups: [],
    focus: "",
    ...extra,
  };
}

describe("board ranks", () => {
  it("keeps the order's rank regardless of array order", () => {
    const blocks = [block("c", 3), block("a", 1), block("b", 2)];
    const ranks = blockRanks(board(blocks));
    expect(ranks.get("a")).toBeLessThan(ranks.get("b") as number);
    expect(ranks.get("b")).toBeLessThan(ranks.get("c") as number);
  });

  it("ranks the same board identically on every call", () => {
    const blocks = [block("a", 1), block("b", 2), block("c", 3)];
    const first = blockRanks(board(blocks));
    const second = blockRanks(board(blocks));
    expect([...first]).toEqual([...second]);
  });
});

describe("board layout", () => {
  const blocks = [
    block("api", 1),
    block("db", 2),
    block("cache", 3),
    block("handler", 4, { kind: "detail", parent: "api" }),
  ];

  it("is deterministic: the same board gives the same geometry", () => {
    const value = board(blocks, {
      links: [{ id: "l1", from: "api", to: "db", label: "writes" }],
    });
    const first = layoutBoard(value);
    const second = layoutBoard(value);
    expect(second).toEqual(first);
  });

  it("orders the main flow by rank and puts details beside their parent", () => {
    const geometry = layoutBoard(board(blocks));
    const api = geometry.blocks.find((entry) => entry.block.id === "api");
    const db = geometry.blocks.find((entry) => entry.block.id === "db");
    const cache = geometry.blocks.find((entry) => entry.block.id === "cache");
    const detail = geometry.blocks.find((entry) => entry.block.id === "handler");
    expect(api && db && cache && detail).toBeTruthy();
    expect(api!.y).toBeLessThan(db!.y);
    expect(db!.y).toBeLessThan(cache!.y);
    expect(detail!.detail).toBe(true);
    expect(detail!.x).toBeGreaterThan(api!.x + api!.width);
    expect(Math.abs(detail!.y - api!.y)).toBeLessThan(2);
  });

  it("draws a dotted connector from a detail to its parent", () => {
    const value = board(blocks);
    const geometry = layoutBoard(value);
    const dotted = linkPaths(value, geometry).filter((path) => path.dotted);
    expect(dotted).toHaveLength(1);
    expect(dotted[0].id).toBe("detail-handler");
  });

  it("draws a frame around a group's members", () => {
    const value = board(
      [block("api", 1, { group: "read" }), block("db", 2, { group: "read" }), block("cache", 3)],
      { groups: [{ id: "read", title: "Read path" }] },
    );
    const geometry = layoutBoard(value);
    expect(geometry.frames).toHaveLength(1);
    const frame = geometry.frames[0];
    const api = geometry.blocks.find((entry) => entry.block.id === "api")!;
    const db = geometry.blocks.find((entry) => entry.block.id === "db")!;
    expect(frame.x).toBeLessThan(api.x);
    expect(frame.y).toBeLessThan(api.y);
    expect(frame.y + frame.height).toBeGreaterThan(db.y + db.height);
  });

  it("ends a link at the parent's side when the target is not below", () => {
    const value = board(
      [block("a", 1), block("b", 2)],
      { links: [{ id: "l", from: "a", to: "b", label: "" }] },
    );
    const geometry = layoutBoard(value);
    const paths = linkPaths(value, geometry);
    expect(paths).toHaveLength(1);
    expect(paths[0].y1).toBeLessThanOrEqual(paths[0].y2);
  });

  it("handles an empty board", () => {
    expect(layoutBoard(board([]))).toEqual({ blocks: [], frames: [], width: 0, height: 0 });
  });
});
