import { describe, expect, it } from "vitest";

import {
  applyPanelHistory,
  normalizePanelItem,
  panelViewLabel,
  type PanelHistoryItem,
} from "./panel";

describe("panel history", () => {
  it("normalizes the archived items and keeps the raw server entry", () => {
    const raw = {
      id: "a3",
      title: "URL shortener",
      view: "board",
      turn_id: "t9",
      board: "b1",
    };
    expect(normalizePanelItem(raw)).toEqual({
      id: "a3",
      title: "URL shortener",
      view: "board",
      turnId: "t9",
      raw,
    });
  });

  it("replaces the list with the newest server order and drops bad items", () => {
    let history: PanelHistoryItem[] = [];
    history = applyPanelHistory(history, {
      items: [
        { id: "a3", title: "URL shortener", view: "board", turn_id: "t9" },
        { title: "no id" },
        { id: "a2", title: "Null checks", view: "code" },
      ],
    });
    expect(history.map((item) => item.id)).toEqual(["a3", "a2"]);

    // A later frame is the full list, not an append.
    history = applyPanelHistory(history, {
      items: [{ id: "a4", title: "Reverse a list", view: "qa" }],
    });
    expect(history.map((item) => item.id)).toEqual(["a4"]);
  });

  it("dedupes ids and tolerates a missing payload", () => {
    const history = applyPanelHistory([], {
      items: [
        { id: "a1", title: "One" },
        { id: "a1", title: "Duplicate" },
      ],
    });
    expect(history.map((item) => item.title)).toEqual(["One"]);
    expect(applyPanelHistory(history, undefined)).toEqual([]);
    expect(applyPanelHistory(history, { items: "nope" })).toEqual([]);
  });

  it("labels views for the Earlier menu", () => {
    expect(panelViewLabel("board")).toBe("Design");
    expect(panelViewLabel("project")).toBe("Project");
    expect(panelViewLabel("qa")).toBe("Notes");
    expect(panelViewLabel("custom")).toBe("Custom");
    expect(panelViewLabel("")).toBe("Topic");
  });
});
