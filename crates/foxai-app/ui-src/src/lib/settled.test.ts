import { describe, expect, it } from "vitest";

import {
  normalizeWhitespace,
  settledPrefix,
  splitBlocks,
  stripUnsureMarker,
} from "./settled";

describe("settledPrefix", () => {
  it("returns nothing until a boundary is reached", () => {
    expect(settledPrefix("")).toBe("");
    expect(settledPrefix("Hello")).toBe("");
    expect(settledPrefix("Hello world, still going")).toBe("");
  });

  it("settles up to a sentence end", () => {
    expect(settledPrefix("Hello world. Next")).toBe("Hello world. ");
    expect(settledPrefix("Really? Next")).toBe("Really? ");
    expect(settledPrefix("Yes! Next")).toBe("Yes! ");
  });

  it("does not treat a decimal point or a mid-word dot as a sentence end", () => {
    expect(settledPrefix("Pi is 3.14")).toBe("");
    expect(settledPrefix("v1.2 more")).toBe("");
  });

  it("settles up to a line end", () => {
    expect(settledPrefix("Line one\nLine two")).toBe("Line one\n");
  });

  it("hides half-written emphasis, code and math", () => {
    expect(settledPrefix("Done. **bold")).toBe("Done. ");
    expect(settledPrefix("Done. `npm")).toBe("Done. ");
    expect(settledPrefix("Done. $5")).toBe("Done. ");
  });

  it("settles balanced inline markers", () => {
    expect(settledPrefix("Hello **world**. More")).toBe("Hello **world**. ");
    expect(settledPrefix("Run `npm`. More")).toBe("Run `npm`. ");
    expect(settledPrefix("Cost $5 and $6. More")).toBe("Cost $5 and $6. ");
  });

  it("hides half-written display math", () => {
    expect(settledPrefix("Done. $$x")).toBe("Done. ");
    expect(settledPrefix("Done. $$x$$. More")).toBe("Done. $$x$$. ");
  });

  it("never settles inside an open code fence", () => {
    const text = "Intro\n\n```js\nconst a = 1\n";
    expect(settledPrefix(text)).toBe("Intro\n\n");
    expect(settledPrefix("Intro\n\n```mermaid\ngraph TD\n")).toBe("Intro\n\n");
  });

  it("settles a whole completed code fence", () => {
    const text = "```js\nconst a = 1\n```\n";
    expect(settledPrefix(text)).toBe(text);
  });
});

describe("settledPrefix monotonicity", () => {
  const answer = [
    "# Heading",
    "",
    "Here is a paragraph with **bold** text, a `code span` and a list:",
    "",
    "1. First item",
    "2. Second item with an intraword snake_case name",
    "",
    "> A quote that ends a sentence. Then another sentence.",
    "",
    "```js",
    "const total = items.reduce((sum, item) => sum + item.price, 0);",
    "```",
    "",
    "Done. That is the answer.",
    "",
  ].join("\n");

  it("only ever grows as the text grows one character at a time", () => {
    let previous = "";
    for (let i = 0; i <= answer.length; i += 1) {
      const current = settledPrefix(answer.slice(0, i));
      expect(current.startsWith(previous)).toBe(true);
      expect(answer.startsWith(current)).toBe(true);
      previous = current;
    }
    expect(previous).toBe(answer);
  });
});

describe("splitBlocks", () => {
  it("splits at blank lines and ignores extra blanks", () => {
    expect(splitBlocks("a\n\nb")).toEqual(["a", "b"]);
    expect(splitBlocks("a\n\n\n   \nb ")).toEqual(["a", "b"]);
    expect(splitBlocks("   ")).toEqual([]);
    expect(splitBlocks("")).toEqual([]);
  });

  it("keeps a fenced code block with blank lines inside it whole", () => {
    const text = "intro\n\n```js\nconst a = 1\n\nconst b = 2\n```\n\nafter";
    expect(splitBlocks(text)).toEqual([
      "intro",
      "```js\nconst a = 1\n\nconst b = 2\n```",
      "after",
    ]);
  });

  it("keeps a mermaid block whole", () => {
    const text = "intro\n\n```mermaid\ngraph TD\n  A --> B\n```";
    expect(splitBlocks(text)).toEqual(["intro", "```mermaid\ngraph TD\n  A --> B\n```"]);
  });
});

describe("stripUnsureMarker", () => {
  it("strips a leading marker line and flags low confidence", () => {
    expect(stripUnsureMarker("[unsure] Hello")).toEqual({ text: "Hello", low: true });
    expect(stripUnsureMarker("[unsure]\nAnswer")).toEqual({ text: "Answer", low: true });
  });

  it("leaves a plain answer untouched", () => {
    expect(stripUnsureMarker("Answer.")).toEqual({ text: "Answer.", low: false });
  });

  it("keeps the marker off screen while streaming", () => {
    const buffer = stripUnsureMarker("[unsure]\nHello. More").text;
    expect(settledPrefix(buffer)).toBe("Hello. ");
  });
});

describe("normalizeWhitespace", () => {
  it("compares text by content", () => {
    expect(normalizeWhitespace("a  b\n\nc")).toBe("a b c");
    expect(normalizeWhitespace("a b c")).toBe("a b c");
  });
});
