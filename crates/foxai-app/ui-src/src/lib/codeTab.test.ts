import { describe, expect, it } from "vitest";

import type { CoachNote } from "../state/coach";
import {
  autoExpandFolders,
  autoSelectCandidate,
  autoSelectTarget,
  coachStatusLine,
  codeTabMode,
  extractSuggestedChanges,
  flatTreeRows,
  reviewAgeLabel,
  splitCoachNotes,
  treeStatuses,
} from "./codeTab";
import { buildProjectTree, type ProjectHighlight } from "./project";

function note(overrides: Partial<CoachNote> = {}): CoachNote {
  return {
    id: "n1",
    turnId: "",
    severity: "bug",
    title: "Off-by-one",
    path: "",
    line: 0,
    markdown: "",
    code: "",
    lang: "",
    resolved: false,
    ...overrides,
  };
}

const FILES = ["README.md", "src/api/list.py", "src/app.ts"];

function highlight(path: string, line: number): ProjectHighlight {
  return { path, line, reason: "Named by the coach", fromNote: true };
}

describe("tree status markers", () => {
  it("marks changed, coach-named and noted files from resolved paths", () => {
    const statuses = treeStatuses(
      FILES,
      ["src/app.ts", "gone.ts"],
      { "src/api/list.py": highlight("src/api/list.py", 58) },
      [
        note({ id: "n1", path: "list.py", line: 58 }),
        note({ id: "n2", path: "src/api/list.py", line: 12 }),
        note({ id: "n3", path: "src/api/list.py", resolved: true }),
      ],
    );
    expect(statuses.changed.has("src/app.ts")).toBe(true);
    expect(statuses.changed.has("gone.ts")).toBe(false);
    expect(statuses.highlighted.has("src/api/list.py")).toBe(true);
    expect(statuses.noteCounts.get("src/api/list.py")).toBe(2);
    expect(statuses.noteCounts.get("src/app.ts") ?? 0).toBe(0);
  });

  it("flattens the tree and keeps auto-expanded folders open", () => {
    const tree = buildProjectTree(FILES);
    const collapsed = flatTreeRows(tree, new Set(["src"]));
    expect(collapsed.map((row) => row.node.path)).toEqual([
      "src",
      "README.md",
    ]);

    const open = autoExpandFolders(tree, ["src/api/list.py"], {});
    expect(open.has("src")).toBe(true);
    expect(open.has("src/api")).toBe(true);
    expect(flatTreeRows(tree).map((row) => row.node.path)).toContain(
      "src/api/list.py",
    );
  });
});

describe("auto-select", () => {
  const now = 1_000_000;

  it("opens a candidate when nothing is selected", () => {
    expect(
      autoSelectTarget({
        candidate: "src/app.ts",
        selectedFile: "",
        selectedAt: 0,
        now,
      }),
    ).toBe("src/app.ts");
  });

  it("keeps a manual pick for 20 s, then lets the coach move on", () => {
    expect(
      autoSelectTarget({
        candidate: "src/app.ts",
        selectedFile: "src/api/list.py",
        selectedAt: now - 10_000,
        now,
      }),
    ).toBe("");
    expect(
      autoSelectTarget({
        candidate: "src/app.ts",
        selectedFile: "src/api/list.py",
        selectedAt: now - 21_000,
        now,
      }),
    ).toBe("src/app.ts");
  });

  it("does not re-open the file already shown, or nothing", () => {
    expect(
      autoSelectTarget({
        candidate: "src/app.ts",
        selectedFile: "src/app.ts",
        selectedAt: 0,
        now,
      }),
    ).toBe("");
    expect(
      autoSelectTarget({
        candidate: "",
        selectedFile: "",
        selectedAt: 0,
        now,
      }),
    ).toBe("");
  });

  it("prefers the newest note, then a change, then a highlight", () => {
    expect(
      autoSelectCandidate(
        [note({ path: "list.py" }), note({ id: "n2", path: "app.ts" })],
        ["README.md"],
        { "src/app.ts": highlight("src/app.ts", 3) },
        FILES,
      ),
    ).toBe("src/api/list.py");
    expect(
      autoSelectCandidate([], ["src/app.ts", "README.md"], {}, FILES),
    ).toBe("src/app.ts");
    expect(
      autoSelectCandidate([], [], { "src/app.ts": highlight("src/app.ts", 3) }, FILES),
    ).toBe("src/app.ts");
  });
});

describe("suggested changes", () => {
  it("reads fences that name a file in their info string", () => {
    const changes = extractSuggestedChanges(
      "Some prose that must not be shown.\n\n```ts src/app.ts\nconst answer = 42;\n```\n\nMore prose.",
      FILES,
    );
    expect(changes).toHaveLength(1);
    expect(changes[0]).toMatchObject({
      path: "src/app.ts",
      language: "typescript",
      code: "const answer = 42;",
    });
  });

  it("reads a path and line from the line before a fence", () => {
    const changes = extractSuggestedChanges(
      "Update `src/api/list.py:58`:\n\n```python\nfor item in items:\n```",
      FILES,
    );
    expect(changes).toHaveLength(1);
    expect(changes[0].path).toBe("src/api/list.py");
    expect(changes[0].line).toBe(58);
    expect(changes[0].language).toBe("python");
  });

  it("drops fences that name no shared file and the prose around them", () => {
    const changes = extractSuggestedChanges(
      "General instructions.\n\n```ts\nconst unrelated = true;\n```\n\n```python\nprint('x')\n```",
      FILES,
    );
    expect(changes).toEqual([]);
  });

  it("dedupes the same path and code", () => {
    const body = "```ts src/app.ts\nconst x = 1;\n```";
    expect(extractSuggestedChanges(`${body}\n\n${body}`, FILES)).toHaveLength(1);
  });
});

describe("Code tab mode", () => {
  it("keeps the project workspace when a project is connected, with or without prose", () => {
    expect(codeTabMode(true, true)).toBe("project");
    expect(codeTabMode(true, false)).toBe("project");
    expect(codeTabMode(false, true)).toBe("answer");
    expect(codeTabMode(false, false)).toBe("empty");
  });
});

describe("coach notes split", () => {
  it("puts file notes inline, pathless notes in the rail and resolved notes in Done", () => {
    const split = splitCoachNotes(
      [
        note({ id: "n1", path: "src/app.ts", title: "Inline" }),
        note({ id: "n2", title: "General" }),
        note({ id: "n3", path: "src/app.ts", resolved: true, title: "Fixed" }),
      ],
      FILES,
    );
    expect(split.byFile["src/app.ts"].map((entry) => entry.id)).toEqual(["n1"]);
    expect(split.general.map((entry) => entry.id)).toEqual(["n2"]);
    expect(split.done.map((entry) => entry.id)).toEqual(["n3"]);
  });
});

describe("status line", () => {
  it("reads like the one-liner under the commands strip", () => {
    expect(
      coachStatusLine({
        watching: true,
        changedCount: 3,
        lastReviewAt: 1_000_000 - 12_000,
        now: 1_000_000,
      }),
    ).toBe("Coach is watching · 3 files changed · last review 12 s ago");
    expect(
      coachStatusLine({
        watching: true,
        changedCount: 1,
        lastReviewAt: 0,
        now: 1_000_000,
      }),
    ).toBe("Coach is watching · 1 file changed");
    expect(reviewAgeLabel(1_000_000, 0)).toBe("");
  });
});
