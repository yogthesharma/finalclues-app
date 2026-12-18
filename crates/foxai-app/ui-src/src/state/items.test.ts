import { describe, expect, it } from "vitest";

import {
  activeContent,
  activeItem,
  applyCoachFix,
  applyParsed,
  changedLines,
  emptyItems,
  extractItems,
  MAX_VERSIONS,
  stepItem,
  stepVersion,
} from "./items";

const SOLUTION = [
  "### two_sum.py",
  "```python",
  "def two_sum(nums, target):",
  "    seen = {}",
  "    return []",
  "```",
  "**Complexity:** O(n) time, O(n) space",
].join("\n");

const PROJECT = [
  "### Folder structure",
  "```text",
  "app/",
  "└── main.py",
  "```",
  "### file: app/main.py",
  "```python",
  "print(1)",
  "```",
  "### Run",
  "```bash",
  "python3 app/main.py",
  "```",
].join("\n");

describe("extractItems", () => {
  it("names a block by the heading above it and drops prose", () => {
    const items = extractItems(SOLUTION);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({
      key: "two_sum.py",
      title: "two_sum.py",
      kind: "code",
      lang: "python",
    });
    expect(items[0].content).toContain("def two_sum");
    expect(items[0].content).not.toContain("Complexity");
  });

  it("reads a folder tree, files and run commands", () => {
    const items = extractItems(PROJECT);
    expect(items.map((item) => [item.key, item.kind])).toEqual([
      ["folder-structure", "tree"],
      ["app/main.py", "code"],
      ["commands:run", "commands"],
    ]);
  });

  it("keys an unnamed block by its first definition, then by language", () => {
    expect(extractItems("```js\nfunction solve(a) {\n  return a;\n}\n```")[0].key).toBe(
      "solve:js",
    );
    expect(extractItems("```python\nprint(1)\n```")[0].key).toBe("snippet:python");
  });

  it("treats mermaid as a diagram and glyph trees as the folder structure", () => {
    expect(extractItems("```mermaid\ngraph TD\nA-->B\n```")[0].kind).toBe("diagram");
    expect(extractItems("```\nsrc/\n├── a.py\n```")[0].key).toBe("folder-structure");
  });

  it("ignores empty blocks and answers with no blocks", () => {
    expect(extractItems("Just prose.")).toEqual([]);
    expect(extractItems("```python\n\n```")).toEqual([]);
  });
});

describe("versions", () => {
  it("keeps every version of the same file and marks the changed lines", () => {
    let state = applyParsed(emptyItems(), extractItems(SOLUTION), 1);
    const fixed = SOLUTION.replace("    return []", "    for i, n in enumerate(nums):\n        pass\n    return []");
    state = applyParsed(state, extractItems(fixed), 2);
    const item = activeItem(state)!;
    expect(item.versions).toHaveLength(2);
    expect(item.current).toBe(1);
    expect(item.versions[1].changedLines).toEqual([3, 4]);
  });

  it("does nothing when the same content arrives again", () => {
    const first = applyParsed(emptyItems(), extractItems(SOLUTION), 1);
    expect(applyParsed(first, extractItems(SOLUTION), 2)).toBe(first);
  });

  it("caps the versions and keeps the first one", () => {
    let state = emptyItems();
    for (let n = 0; n < MAX_VERSIONS + 5; n += 1) {
      state = applyParsed(state, extractItems(`### a.py\n\`\`\`python\nx = ${n}\n\`\`\``), n);
    }
    const item = activeItem(state)!;
    expect(item.versions).toHaveLength(MAX_VERSIONS);
    expect(item.versions[0].content).toBe("x = 0");
    expect(item.versions[MAX_VERSIONS - 1].content).toBe(`x = ${MAX_VERSIONS + 4}`);
  });

  it("makes the first changed code item active, not the tree", () => {
    const state = applyParsed(emptyItems(), extractItems(PROJECT), 1);
    expect(state.activeKey).toBe("app/main.py");
    expect(state.items.map((item) => item.key)).toEqual([
      "folder-structure",
      "app/main.py",
      "commands:run",
    ]);
  });

  it("steps through versions without wrapping and through items with wrapping", () => {
    let state = applyParsed(emptyItems(), extractItems(PROJECT), 1);
    state = applyParsed(state, extractItems("### file: app/main.py\n```python\nprint(2)\n```"), 2);
    expect(activeContent(state)).toBe("print(2)");
    state = stepVersion(state, -1);
    expect(activeContent(state)).toBe("print(1)");
    expect(stepVersion(state, -1)).toBe(state);
    state = stepItem(state, 1);
    expect(activeItem(state)!.key).not.toBe("app/main.py");
    state = stepItem(stepItem(state, 1), 1);
    expect(activeItem(state)!.key).toBe("app/main.py");
  });
});

describe("coach fixes", () => {
  it("adds each fix as a version of that file's fix item", () => {
    let state = applyCoachFix(
      emptyItems(),
      { title: "Off-by-one", path: "src/list.py", line: 12, code: "def page(n):\n    return n", lang: "python" },
      1,
    );
    state = applyCoachFix(
      state,
      { title: "Wrong key", path: "src/list.py", code: "def page(n):\n    return n * 2", lang: "python" },
      2,
    );
    const item = activeItem(state)!;
    expect(item.key).toBe("fix:src/list.py");
    expect(item.title).toBe("list.py fix");
    expect(item.versions.map((version) => version.label)).toEqual(["Off-by-one", "Wrong key"]);
    expect(item.versions[0].line).toBe(12);
  });

  it("ignores a note without code", () => {
    const state = emptyItems();
    expect(applyCoachFix(state, { title: "Bug", code: "" }, 1)).toBe(state);
  });
});

describe("changedLines", () => {
  it("marks inserted and edited lines only", () => {
    expect(changedLines("a\nb\nc", "a\nB\nc\nd")).toEqual([2, 4]);
    expect(changedLines("a", "a")).toEqual([]);
  });
});
