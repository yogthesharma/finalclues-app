import { beforeEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("./bridge", () => ({ invoke: invokeMock }));

import {
  buildProjectTree,
  extractCommands,
  projectBasename,
  projectFileText,
  projectHighlights,
  sameProjectFile,
} from "./project";

describe("project tree", () => {
  it("builds nested folders from the synced paths, folders first", () => {
    const tree = buildProjectTree([
      "src/app.ts",
      "src/api/list.py",
      "src/api/list.py",
      "README.md",
      "",
      "/src/utils/one.ts",
    ]);
    expect(tree.map((node) => `${node.dir ? "d" : "f"}:${node.path}`)).toEqual([
      "d:src",
      "f:README.md",
    ]);
    expect(tree[0].children.map((node) => node.path)).toEqual([
      "src/api",
      "src/utils",
      "src/app.ts",
    ]);
    expect(tree[0].children[0].children.map((node) => node.path)).toEqual([
      "src/api/list.py",
    ]);
    expect(tree[0].children[1].children[0].name).toBe("one.ts");
  });

  it("compares paths by exact path or basename", () => {
    expect(sameProjectFile("src/api/list.py", "list.py")).toBe(true);
    expect(sameProjectFile("src/api/list.py", "src/api/list.py")).toBe(true);
    expect(sameProjectFile("src/a.py", "src/b.py")).toBe(false);
    expect(projectBasename("src/api/list.py")).toBe("list.py");
  });
});

describe("project highlights", () => {
  const PATHS = ["src/api/list.py", "src/api/users.py", "index.ts", "src/app.ts"];

  it("prefers coach notes and carries their line and reason", () => {
    const found = projectHighlights(
      PATHS,
      [{ path: "src/api/list.py", line: 58, title: "Add the null check" }],
      "",
    );
    expect(found["src/api/list.py"]).toMatchObject({
      line: 58,
      reason: "Add the null check",
      fromNote: true,
    });
  });

  it("matches full relative paths and lines in the answer text", () => {
    const found = projectHighlights(
      PATHS,
      [],
      "Change `src/api/users.py:12` and then index.ts.",
    );
    expect(found["src/api/users.py"]).toMatchObject({
      line: 12,
      reason: "Mentioned in the answer",
      fromNote: false,
    });
    expect(found["index.ts"]).toMatchObject({
      line: 0,
      reason: "Mentioned in the answer",
    });
  });

  it("resolves a note's basename and never matches an ambiguous basename", () => {
    const byNote = projectHighlights(
      PATHS,
      [{ path: "list.py", line: 0, title: "Off-by-one" }],
      "",
    );
    expect(byNote["src/api/list.py"]?.reason).toBe("Off-by-one");

    // "users.py" appears only as part of a longer word, and "list.py" is not
    // unique here, so neither bare word lights anything up.
    const ambiguous = projectHighlights(
      ["a/list.py", "b/list.py"],
      [],
      "look at list.py and myusers.py",
    );
    expect(Object.keys(ambiguous)).toEqual([]);
  });

  it("keeps a note's line when the answer also names the file", () => {
    const found = projectHighlights(
      PATHS,
      [{ path: "src/api/list.py", line: 58, title: "Add the null check" }],
      "See src/api/list.py:99.",
    );
    expect(found["src/api/list.py"]).toMatchObject({
      line: 58,
      reason: "Add the null check",
      fromNote: true,
    });
  });
});

describe("project file preview", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("asks the session for the shared file's text with a normalized path", async () => {
    const file = {
      path: "src/app.ts",
      text: "const answer = 42;\n",
      truncated: false,
      language: "typescript",
    };
    invokeMock.mockResolvedValueOnce(file);

    await expect(projectFileText("./src/app.ts")).resolves.toEqual(file);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith("project_file_text", {
      path: "src/app.ts",
    });
  });

  it("propagates the session's refusal (a secret or an outside path)", async () => {
    invokeMock.mockRejectedValueOnce("That file is not shared.");
    await expect(projectFileText("../secrets.env")).rejects.toBe(
      "That file is not shared.",
    );
    expect(invokeMock).toHaveBeenCalledWith("project_file_text", {
      path: "../secrets.env",
    });
  });
});

describe("command extraction", () => {  it("reads fenced shell blocks and $ lines, newest source first", () => {
    const commands = extractCommands([
      {
        source: "note",
        text: "Fix it:\n\n```bash\n# note to self\npytest -q\nnpm test\n```",
      },
      { source: "answer", text: "Then run:\n$ git status --short\n$ npm test\n" },
    ]);
    expect(commands.map((entry) => entry.command)).toEqual([
      "pytest -q",
      "npm test",
      "git status --short",
    ]);
    expect(commands[0].source).toBe("note");
    expect(commands[2].source).toBe("answer");
  });

  it("joins continuation lines and ignores non-shell fences", () => {
    const commands = extractCommands([
      {
        source: "answer",
        text: "```sh\ncurl -X POST \\\n  -d value\n```\n\n```python\nprint('hi')\n```",
      },
    ]);
    expect(commands.map((entry) => entry.command)).toEqual([
      "curl -X POST -d value",
    ]);
  });

  it("dedupes across notes and answers", () => {
    const commands = extractCommands([
      { source: "note", text: "```sh\nls -la\n```" },
      { source: "answer", text: "```bash\nls -la\nrm -rf x\n```" },
    ]);
    expect(commands.map((entry) => entry.command)).toEqual(["ls -la", "rm -rf x"]);
  });
});
