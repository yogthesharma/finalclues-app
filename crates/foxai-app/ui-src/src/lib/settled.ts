/**
 * Settledness for streaming Markdown.
 *
 * The overlay streams an answer one chunk at a time. Re-parsing the whole
 * growing buffer on every chunk makes text already on screen re-flow: a
 * half-finished list, an unclosed `**bold` marker or an open code fence changes
 * how the text above it renders until the construct completes. This module
 * decides how much of a streaming answer is safe to render and where its
 * top-level blocks end, so the UI can freeze what is already on screen and only
 * append below it.
 *
 * Nothing here touches the DOM or React: it is pure text handling so it can be
 * tested on its own and reused by the state layer.
 */

/** A blank line, with optional trailing spaces, separates two blocks. */
const BLANK_LINE = /\r?\n[ \t]*\r?\n/;
/** A line that opens (or closes) a fenced code block. */
const FENCE_LINE = /^\s*(`{3,}|~{3,})(.*)$/;
/** Marker an older server prefixes to a low-confidence answer. */
const UNSURE_MARKER = /^\s*\[unsure\]\s*(?:\r?\n)?/i;

/** Which fence is open, so only a matching fence of the same kind closes it. */
interface OpenFence {
  char: string;
  length: number;
}

function isSpace(ch: string): boolean {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\r";
}

function asFence(line: string): OpenFence | null {
  const match = FENCE_LINE.exec(line);
  if (!match) return null;
  return { char: match[1][0], length: match[1].length };
}

function closesFence(fence: OpenFence | null, open: OpenFence): boolean {
  return Boolean(fence && fence.char === open.char && fence.length >= open.length);
}

/**
 * Strip a leading `[unsure]` marker line. Returns the cleaned text and whether
 * the marker was there, so callers can also mark the answer low confidence.
 */
export function stripUnsureMarker(text: string): { text: string; low: boolean } {
  const source = String(text ?? "");
  const match = UNSURE_MARKER.exec(source);
  if (!match) return { text: source, low: false };
  return { text: source.slice(match[0].length), low: true };
}

/** Collapse runs of whitespace so two texts can be compared by content. */
export function normalizeWhitespace(text: string): string {
  return String(text ?? "").replace(/\s+/g, " ").trim();
}

/** Whether every fenced code block in `lines` is closed. */
function fencesClosed(lines: string[]): boolean {
  let open: OpenFence | null = null;
  for (const line of lines) {
    const fence = asFence(line);
    if (open) {
      if (closesFence(fence, open)) open = null;
      continue;
    }
    if (fence) open = fence;
  }
  return open === null;
}

/**
 * Drop fenced code regions, keeping their line count so paragraphs around them
 * stay separated. Markers inside code never count as Markdown.
 */
function withoutFences(text: string): string {
  const kept: string[] = [];
  let open: OpenFence | null = null;
  for (const line of text.split(/\r?\n/)) {
    const fence = asFence(line);
    if (open) {
      if (closesFence(fence, open)) open = null;
      kept.push("");
      continue;
    }
    if (fence) {
      open = fence;
      kept.push("");
      continue;
    }
    kept.push(line);
  }
  return kept.join("\n");
}

/** The final blank-line separated paragraph of `text`. */
function lastParagraph(text: string): string {
  const parts = text.split(BLANK_LINE);
  return parts[parts.length - 1] ?? "";
}

/** Remove inline code spans so their contents are not read as Markdown. */
function withoutInlineCode(text: string): string {
  return text.replace(/`[^`\n]*`/g, "");
}

function countMatches(text: string, re: RegExp): number {
  return (text.match(re) ?? []).length;
}

/**
 * Whether the emphasis, code and math markers in one paragraph are balanced,
 * i.e. none of them opens a construct that is still looking for its partner.
 */
function markersBalanced(paragraph: string): boolean {
  const plain = withoutInlineCode(paragraph);
  // An intraword underscore (`snake_case`) is not emphasis.
  const plain2 = plain.replace(/(\w)_(?=\w)/g, "$1");
  // A lone asterisk with space on both sides (`2 * 3`) is not emphasis either.
  const spaced = plain2.replace(/(^|\s)\*(\s|$)/g, "$1$2");

  const bold = countMatches(spaced, /\*\*/g);
  const italic = countMatches(spaced.replace(/\*\*/g, ""), /\*/g);
  const underline = countMatches(spaced.replace(/__/g, ""), /_/g);
  const backticks = countMatches(paragraph, /`/g);
  // `$$…$$` is display math, `$…$` inline: either must be paired.
  const displayMath = countMatches(plain, /\$\$/g);
  const inlineMath = countMatches(plain.replace(/\$\$/g, ""), /\$/g);

  return (
    bold % 2 === 0 &&
    italic % 2 === 0 &&
    underline % 2 === 0 &&
    backticks % 2 === 0 &&
    displayMath % 2 === 0 &&
    inlineMath % 2 === 0
  );
}

/** Positions where the text may be cut: after a newline or a sentence end. */
function cutPoints(text: string): number[] {
  const points = new Set<number>();
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === "\n") {
      points.add(i + 1);
    } else if (ch === "." || ch === "?" || ch === "!") {
      let end = i + 1;
      if (end < text.length && isSpace(text[end])) {
        while (end < text.length && isSpace(text[end])) end += 1;
        points.add(end);
      }
    }
  }
  return [...points].sort((a, b) => a - b);
}

/** Whether `prefix` (which ends at a cut point) is safe to render as-is. */
function safeToRender(prefix: string): boolean {
  if (!fencesClosed(prefix.split(/\r?\n/))) return false;
  return markersBalanced(lastParagraph(withoutFences(prefix)));
}

/**
 * The longest prefix of a streaming Markdown text that is safe to render: it
 * ends at a newline or a sentence end, no code fence is open, and the last
 * paragraph has no half-written `**`, `*`, `_`, `` ` `` or `$…$` marker. The
 * result only ever grows as the text grows, so text already on screen stays put.
 * Returns "" when no boundary is safe yet.
 */
export function settledPrefix(text: string): string {
  const source = String(text ?? "");
  if (!source) return "";
  const points = cutPoints(source);
  for (let i = points.length - 1; i >= 0; i -= 1) {
    const cut = points[i];
    if (safeToRender(source.slice(0, cut))) return source.slice(0, cut);
  }
  return "";
}

/**
 * Split settled Markdown into top-level blocks at blank lines, keeping fenced
 * code blocks (including ```mermaid) whole. Each block is trimmed of blank
 * lines but keeps its internal spacing, so a block's content is stable.
 */
export function splitBlocks(text: string): string[] {
  const source = String(text ?? "");
  if (!source.trim()) return [];

  const blocks: string[] = [];
  let current: string[] = [];
  let open: OpenFence | null = null;

  const flush = () => {
    const lines = [...current];
    while (lines.length && !lines[0].trim()) lines.shift();
    while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
    if (lines.length) {
      const last = lines.length - 1;
      lines[last] = lines[last].replace(/\s+$/, "");
      if (lines[last]) blocks.push(lines.join("\n"));
    }
    current = [];
  };

  for (const line of source.split(/\r?\n/)) {
    const fence = asFence(line);
    if (open) {
      current.push(line);
      if (closesFence(fence, open)) open = null;
      continue;
    }
    if (fence) {
      open = fence;
      current.push(line);
      continue;
    }
    if (!line.trim()) {
      flush();
      continue;
    }
    current.push(line);
  }
  flush();
  return blocks;
}
