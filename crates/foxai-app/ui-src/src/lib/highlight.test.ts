import { describe, expect, it } from "vitest";

import { escapeCodeText, highlightCode, highlightedLines } from "./highlight";

describe("line-splitting highlighted code", () => {
  it("produces one fragment per source line", () => {
    expect(highlightedLines("a\nb\n")).toEqual(["a", "b"]);
    expect(highlightedLines("a\nb")).toEqual(["a", "b"]);
    expect(highlightedLines("")).toEqual([""]);
  });

  it("closes and reopens a token that crosses a line", () => {
    const html = highlightCode("/* one\n   two */\nlet x = 1;\n", "rust");
    expect(html).toBeTruthy();
    const lines = highlightedLines(html as string);
    expect(lines).toHaveLength(3);
    for (const line of lines) {
      expect(line.split("<span").length).toBe(line.split("</span>").length);
    }
    expect(lines[0]).toContain("tok-comment");
    expect(lines[1]).toContain("tok-comment");
    expect(lines[2]).toContain("tok-keyword");
  });

  it("escapes plain text when no highlighter applies", () => {
    expect(escapeCodeText("<b>&'\"")).toBe("&lt;b&gt;&amp;&#39;&quot;");
  });
});
