import { beforeEach, describe, expect, it, vi } from "vitest";

import { applySnapshot, EMPTY_BOARD_STATE, type BoardSnapshotPayload } from "./board";
import {
  applyBoardActive,
  applyBoardOps,
  applyBoardSnapshot,
  applyCoachNoteFrame,
  applyWindowStart,
  applyWindowResponse,
  autoSelectFile,
  clearSelectedFile,
  overlayStore,
  selectFile,
} from "./overlay";

// The overlay store batches renders on an animation frame; in Node there is no
// frame, so flush synchronously.
vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
  callback(0);
  return 1;
});
vi.stubGlobal("cancelAnimationFrame", () => {});

const SNAPSHOT: BoardSnapshotPayload = {
  active: "",
  boards: [
    {
      id: "b1",
      title: "URL shortener",
      created_ms: 1,
      blocks: [{ id: "api", title: "API", kind: "service", order: 1 }],
      links: [],
      groups: [],
    },
    {
      id: "b2",
      title: "Chat app",
      created_ms: 2,
      blocks: [],
      links: [],
      groups: [],
    },
  ],
};

const INITIAL = structuredClone(overlayStore.peek());

/** Reset the store and act as if a project folder is connected (the Code tab
 * has content even before the first answer, which is what hid the board). */
function connectProject(): void {
  overlayStore.set(() => structuredClone(INITIAL));
  overlayStore.set((state) => ({
    ...state,
    activeTab: "code",
    overlay: {
      ...state.overlay,
      shared: { name: "proj", files: 3, source: "manual" },
    },
    board: applySnapshot(EMPTY_BOARD_STATE, SNAPSHOT),
  }));
}

describe("tab focus requests", () => {
  beforeEach(() => {
    overlayStore.set(() => structuredClone(INITIAL));
  });

  it("selects Design when a board becomes active under a connected project", () => {
    connectProject();
    expect(overlayStore.peek().focusTab).toBeNull();

    applyBoardActive({ board: "b1" });

    const state = overlayStore.peek();
    expect(state.focusTab).toEqual({ name: "design", seq: 1 });
    // The view selects the tab; the handler only asks for it.
    expect(state.activeTab).toBe("code");
    expect(state.panelCleared).toBe(false);
  });

  it("does not ask again for incremental ops on the board already shown", () => {
    connectProject();
    applyBoardActive({ board: "b1" });

    applyBoardOps({
      board: "b1",
      turn_id: "t1",
      ops: [{ op: "add_block", id: "cache", title: "Redis", kind: "store", order: 2 }],
    });
    applyBoardOps({ board: "b1", ops: [{ op: "focus", id: "cache" }] });

    expect(overlayStore.peek().focusTab).toEqual({ name: "design", seq: 1 });
  });

  it("selects Design for a batch that creates a new board", () => {
    connectProject();
    applyBoardOps({ board: "b1", ops: [{ op: "new_board", id: "b3", title: "Search" }] });
    expect(overlayStore.peek().focusTab).toEqual({ name: "design", seq: 1 });

    // The follow-up ops on the new board do not ask again.
    applyBoardOps({ board: "b3", ops: [{ op: "add_block", id: "x", title: "X" }] });
    expect(overlayStore.peek().focusTab).toEqual({ name: "design", seq: 1 });
  });

  it("selects Design for the first board of a call", () => {
    connectProject();
    applyBoardSnapshot({
      boards: [{ id: "b1", title: "URL shortener", blocks: [], links: [], groups: [] }],
      active: "b1",
    });
    expect(overlayStore.peek().focusTab).toEqual({ name: "design", seq: 1 });
  });

  it("selects Code for a window answer whose view is code or project", () => {
    connectProject();
    applyWindowStart({ view: "code", tab: "code", turnId: "t1", title: "Add tests" });
    expect(overlayStore.peek().focusTab).toEqual({ name: "code", seq: 1 });

    applyWindowResponse({ view: "project", tab: "code", content: "Done" });
    // The finished answer never pulls the user back to a tab they left.
    expect(overlayStore.peek().focusTab).toEqual({ name: "code", seq: 1 });
  });

  it("maps the view when a frame carries no tab hint", () => {
    applyWindowStart({ view: "workflow", turnId: "t1" });
    expect(overlayStore.peek().focusTab).toEqual({ name: "design", seq: 1 });
  });

  it("never steals focus for a coach note", () => {
    connectProject();
    applyBoardActive({ board: "b1" });
    const before = overlayStore.peek().focusTab;

    applyCoachNoteFrame({
      id: "n1",
      severity: "bug",
      title: "Off-by-one",
      path: "src/app.py",
      line: 4,
      markdown: "The loop starts at 1.",
    });

    expect(overlayStore.peek().coachNotes).toHaveLength(1);
    expect(overlayStore.peek().focusTab).toEqual(before);
  });
});

describe("project file selection", () => {
  beforeEach(() => {
    overlayStore.set(() => structuredClone(INITIAL));
  });

  it("stamps a manual pick and leaves automatic picks unstamped", () => {
    const before = Date.now();
    selectFile("src/app.py");
    expect(overlayStore.peek().selectedFile).toBe("src/app.py");
    expect(overlayStore.peek().selectedFileAt).toBeGreaterThanOrEqual(before);

    autoSelectFile("src/api/list.py");
    expect(overlayStore.peek().selectedFile).toBe("src/api/list.py");
    expect(overlayStore.peek().selectedFileAt).toBe(0);

    clearSelectedFile();
    expect(overlayStore.peek().selectedFile).toBe("");
  });

  it("stamps the latest coach review time", () => {
    applyCoachNoteFrame({ id: "n1", severity: "tip", title: "Looks good" });
    expect(overlayStore.peek().coachReviewAt).toBeGreaterThan(0);
  });
});
