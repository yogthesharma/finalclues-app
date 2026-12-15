import { describe, expect, it } from "vitest";

import {
  filterSeries,
  lastUsedLabel,
  nextHighlight,
  seriesButton,
  seriesChoices,
  startKeyCommand,
  startTitle,
  type SeriesChoice,
} from "./startCard";
import type { CallPrompt, MeetingsView } from "./types";

function view(overrides: Partial<MeetingsView> = {}): MeetingsView {
  return {
    folders: [
      { id: "s1", name: "Daily standup" },
      { id: "s2", name: "Weekly review" },
      { id: "auto", name: "Quick call notes", auto: true },
      { id: "s3", name: "Sprint planning" },
    ],
    meetings: [
      { id: "m1", title: "First", folderId: "s1", created: 100 },
      { id: "m2", title: "Second", folderId: "s2", created: 300 },
      { id: "m3", title: "Old", folderId: "s1", created: 200 },
      { id: "m4", title: "Quick", folderId: "auto", folderAuto: true, created: 900 },
    ],
    ...overrides,
  };
}

const SERIES: SeriesChoice[] = seriesChoices(view());
const DETECTED: CallPrompt = { app: "Zoom", source: "detected" };
const SUGGESTED: CallPrompt = {
  app: "Zoom",
  title: "Design sync",
  source: "detected",
  suggestedFolder: { id: "s2", name: "Weekly review" },
};

describe("startTitle", () => {
  it("names the detected call, the manual listen and the plain start", () => {
    expect(startTitle(undefined)).toBe("Start a meeting");
    expect(startTitle(DETECTED)).toBe("Zoom call detected");
    expect(startTitle(SUGGESTED)).toBe("Design sync detected");
    expect(startTitle({ app: "Meet", source: "manual" })).toBe("Start listening");
    expect(startTitle({ app: "Zoom", source: "silence" })).toBe(
      "Start a meeting",
    );
  });

  it("falls back to 'A call' when the app is unknown", () => {
    expect(startTitle({ app: "", source: "detected" })).toBe(
      "A call call detected",
    );
  });
});

describe("seriesButton", () => {
  it("continues the suggested Series on C", () => {
    expect(seriesButton(SUGGESTED)).toEqual({
      kind: "continue",
      label: "Continue Weekly review",
      key: "C",
      folderId: "s2",
    });
  });

  it("falls back to the picker on S without a suggestion", () => {
    expect(seriesButton(undefined)).toEqual({
      kind: "pick",
      label: "Series meeting",
      key: "S",
      folderId: "",
    });
    expect(seriesButton(DETECTED)).toMatchObject({ kind: "pick", key: "S" });
    expect(
      seriesButton({ app: "Zoom", source: "detected", suggestedFolder: { id: "x", name: "" } }),
    ).toMatchObject({ kind: "continue", label: "Continue Series" });
  });
});

describe("seriesChoices", () => {
  it("drops the hidden auto folder and sorts by most recently used", () => {
    expect(SERIES.map((choice) => choice.id)).toEqual(["s2", "s1", "s3"]);
    expect(SERIES.every((choice) => !choice.create)).toBe(true);
  });

  it("falls back to the name when nothing was used", () => {
    const choices = seriesChoices({
      folders: [
        { id: "b", name: "Beta" },
        { id: "a", name: "Alpha" },
      ],
      meetings: [],
    });
    expect(choices.map((choice) => choice.name)).toEqual(["Alpha", "Beta"]);
  });
});

describe("filterSeries", () => {
  it("filters by a case-insensitive substring", () => {
    expect(filterSeries(SERIES, "week").map((row) => row.name)).toEqual([
      "Weekly review",
      "week",
    ]);
    expect(filterSeries(SERIES, "  SPRINT  ").map((row) => row.name)).toEqual([
      "Sprint planning",
      "SPRINT",
    ]);
  });

  it("puts the create row last so Enter starts a matching Series first", () => {
    const rows = filterSeries(SERIES, "week");
    expect(rows[0]).toMatchObject({ id: "s2", create: false });
    expect(rows[rows.length - 1]).toMatchObject({ create: true });
  });

  it("lists everything for an empty search", () => {
    expect(filterSeries(SERIES, "").map((row) => row.name)).toEqual([
      "Weekly review",
      "Daily standup",
      "Sprint planning",
    ]);
  });

  it("offers to create a name that is not in the list", () => {
    const rows = filterSeries(SERIES, "Board sync");
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ create: true, name: "Board sync", id: "" });
  });

  it("does not offer to create an existing name, even in another case", () => {
    const rows = filterSeries(SERIES, "weekly REVIEW");
    expect(rows.map((row) => row.name)).toEqual(["Weekly review"]);
    expect(rows.some((row) => row.create)).toBe(false);
  });
});

describe("startKeyCommand", () => {
  const base = {
    step: "start" as const,
    call: undefined as CallPrompt | undefined,
    choices: SERIES,
    highlight: 0,
    inField: false,
    expanded: false,
  };

  it("switches to the Series step on S or F", () => {
    for (const key of ["s", "S", "f", "F"]) {
      expect(startKeyCommand({ ...base, key, call: undefined })).toEqual({
        kind: "series",
      });
    }
  });

  it("opens the picker for S even when a Series is suggested", () => {
    expect(startKeyCommand({ ...base, key: "s", call: SUGGESTED })).toEqual({
      kind: "series",
    });
  });

  it("starts a new meeting on N", () => {
    expect(startKeyCommand({ ...base, key: "n", call: undefined })).toEqual({
      kind: "new-meeting",
    });
    expect(startKeyCommand({ ...base, key: "N", call: SUGGESTED })).toEqual({
      kind: "new-meeting",
    });
  });

  it("continues the suggested Series on C", () => {
    expect(
      startKeyCommand({ ...base, key: "c", call: SUGGESTED }),
    ).toEqual({ kind: "continue", folderId: "s2" });
    expect(
      startKeyCommand({ ...base, key: "C", call: DETECTED }),
    ).toBeNull();
  });

  it("expands on E and collapses on E", () => {
    expect(startKeyCommand({ ...base, key: "e", call: undefined })).toEqual({
      kind: "expand",
    });
    expect(
      startKeyCommand({ ...base, key: "E", expanded: true, call: SUGGESTED }),
    ).toEqual({ kind: "collapse" });
  });

  it("collapses on Esc before dismissing or hiding", () => {
    expect(
      startKeyCommand({ ...base, key: "Escape", expanded: true }),
    ).toEqual({ kind: "collapse" });
    expect(
      startKeyCommand({ ...base, key: "Escape", expanded: true, call: DETECTED }),
    ).toEqual({ kind: "collapse" });
    expect(startKeyCommand({ ...base, key: "Escape", call: DETECTED })).toEqual({
      kind: "dismiss",
    });
    expect(
      startKeyCommand({ ...base, key: "Escape", call: undefined }),
    ).toEqual({ kind: "hide" });
  });

  it("keeps field keys away from the card", () => {
    expect(
      startKeyCommand({ ...base, key: "n", call: undefined, inField: true }),
    ).toBeNull();
    expect(
      startKeyCommand({ ...base, key: "Escape", call: DETECTED, inField: true }),
    ).toBeNull();
    expect(
      startKeyCommand({ ...base, key: "E", expanded: true, inField: true }),
    ).toBeNull();
  });

  it("moves and starts in the Series step, where the search field is focused", () => {
    const series = { ...base, step: "series" as const, inField: true };
    expect(startKeyCommand({ ...series, key: "ArrowDown" })).toEqual({
      kind: "move",
      delta: 1,
    });
    expect(startKeyCommand({ ...series, key: "ArrowUp" })).toEqual({
      kind: "move",
      delta: -1,
    });
    expect(startKeyCommand({ ...series, key: "Enter", highlight: 1 })).toEqual({
      kind: "start",
      id: "s1",
    });
    expect(startKeyCommand({ ...series, key: "Escape" })).toEqual({
      kind: "back",
    });
    expect(startKeyCommand({ ...series, key: "n" })).toBeNull();
  });

  it("creates the typed Series when Enter lands on the create row", () => {
    const rows = filterSeries(SERIES, "Board sync");
    expect(
      startKeyCommand({
        ...base,
        step: "series",
        key: "Enter",
        choices: rows,
        highlight: 0,
        inField: true,
      }),
    ).toEqual({ kind: "create", name: "Board sync" });
  });

  it("does nothing on Enter with no rows to pick", () => {
    expect(
      startKeyCommand({
        ...base,
        step: "series",
        key: "Enter",
        choices: [],
      }),
    ).toBeNull();
  });
});

describe("nextHighlight", () => {
  it("wraps at both ends", () => {
    expect(nextHighlight(0, 1, 3)).toBe(1);
    expect(nextHighlight(2, 1, 3)).toBe(0);
    expect(nextHighlight(0, -1, 3)).toBe(2);
    expect(nextHighlight(0, 1, 0)).toBe(0);
  });
});

describe("lastUsedLabel", () => {
  const now = new Date(2026, 11, 15, 15, 0, 0).getTime();
  const at = (days: number) => new Date(2026, 11, 15 - days, 10, 0, 0).getTime();

  it("names recent days and counts older ones", () => {
    expect(lastUsedLabel(0, now)).toBe("");
    expect(lastUsedLabel(at(0), now)).toBe("Today");
    expect(lastUsedLabel(at(1), now)).toBe("Yesterday");
    expect(lastUsedLabel(at(3), now)).toBe("3 days ago");
    expect(lastUsedLabel(at(8), now)).toBe("Last week");
    expect(lastUsedLabel(at(20), now)).toBe("2 weeks ago");
    expect(lastUsedLabel(at(40), now)).toBe("Last month");
    expect(lastUsedLabel(at(95), now)).toBe("3 months ago");
  });

  it("accepts timestamps in seconds", () => {
    expect(lastUsedLabel(Math.floor(at(3) / 1000), now)).toBe("3 days ago");
  });
});
