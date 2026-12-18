/**
 * The Code tab's on-screen items: code files and snippets, diagrams, folder
 * trees and run commands, each kept with every version it had in the meeting.
 *
 * The live agent answers code questions with only what goes on screen: a
 * `### <name>` line and one fenced block per thing. Each named block is an
 * item; when a later answer (or a coach fix) brings the same name with new
 * content, it becomes the item's next version, so the person can flip back to
 * v1 at any time. Everything here is pure; the overlay store holds the state.
 */

export type ItemKind = "code" | "diagram" | "tree" | "commands";

export interface ItemVersion {
  content: string;
  lang: string;
  /** Short label: the fix title for a coach fix, empty for an answer. */
  label: string;
  /** Line the label points at (a coach fix), 0 when unknown. */
  line: number;
  at: number;
  /** 1-based lines that are new or changed compared with the previous version. */
  changedLines: number[];
}

export interface Item {
  key: string;
  title: string;
  kind: ItemKind;
  versions: ItemVersion[];
  /** Index of the version shown. */
  current: number;
  updatedAt: number;
}

export interface ItemsState {
  /** Most recently updated first. */
  items: Item[];
  activeKey: string;
}

export interface ParsedItem {
  key: string;
  title: string;
  kind: ItemKind;
  lang: string;
  content: string;
}

export interface CoachFix {
  title?: unknown;
  path?: unknown;
  line?: unknown;
  code?: unknown;
  lang?: unknown;
}

/** At most this many versions are kept per item (the first and the newest). */
export const MAX_VERSIONS = 20;

export function emptyItems(): ItemsState {
  return { items: [], activeKey: "" };
}

const FENCE = /^\s*(`{3,}|~{3,})\s*([^\s`]*)[^\n]*$/;
const HEADING = /^\s*#{2,4}\s+(.+?)\s*:?\s*$/;
const BOLD_LINE = /^\s*\*\*([^*]+?)\*\*\s*:?\s*$/;
const COMMAND_LANGS = new Set([
  "bash",
  "sh",
  "shell",
  "console",
  "zsh",
  "powershell",
  "ps1",
  "cmd",
  "bat",
  "terminal",
]);
const PLAIN_LANGS = new Set(["", "text", "txt", "plain", "plaintext", "tree"]);
const TREE_GLYPHS = /[├└│]/;
const DEFINITION =
  /^\s*(?:export\s+)?(?:async\s+)?(?:def|function|class|fn|func|struct|interface)\s+([A-Za-z_$][\w$]*)/m;
const CONST_DEFINITION = /^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=/m;

function cleanName(value: string): string {
  return value
    .replace(/^file\s*:\s*/i, "")
    .replace(/[`*]/g, "")
    .replace(/\s+—.*$/, "")
    .trim();
}

function normaliseKey(value: string): string {
  return value
    .trim()
    .replace(/\\/g, "/")
    .replace(/^\.\//, "")
    .toLowerCase();
}

function basename(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** The kind and key of one fenced block, given its language and its name. */
function classify(
  lang: string,
  name: string,
  content: string,
): { kind: ItemKind; key: string; title: string } {
  const lower = name.toLowerCase();
  if (lang === "mermaid") {
    return {
      kind: "diagram",
      key: name ? `diagram:${normaliseKey(name)}` : "diagram",
      title: name || "Diagram",
    };
  }
  if (
    PLAIN_LANGS.has(lang) &&
    (/structure|tree/.test(lower) || TREE_GLYPHS.test(content))
  ) {
    return { kind: "tree", key: "folder-structure", title: "Folder structure" };
  }
  if (lower === "run" || lower === "setup" || COMMAND_LANGS.has(lang)) {
    const title = name || "Run";
    return { kind: "commands", key: `commands:${normaliseKey(title)}`, title };
  }
  if (name) return { kind: "code", key: normaliseKey(name), title: name };
  const definition =
    content.match(DEFINITION)?.[1] ?? content.match(CONST_DEFINITION)?.[1];
  if (definition) {
    return {
      kind: "code",
      key: `${definition.toLowerCase()}:${lang}`,
      title: definition,
    };
  }
  return {
    kind: "code",
    key: `snippet:${lang || "code"}`,
    title: lang ? `${lang} snippet` : "Snippet",
  };
}

/**
 * The fenced blocks of an answer, each named by the heading or bold line right
 * above it. Prose between the blocks is not an item and is dropped.
 */
export function extractItems(markdown: unknown): ParsedItem[] {
  const lines = String(markdown ?? "")
    .replace(/\r\n?/g, "\n")
    .split("\n");
  const out: ParsedItem[] = [];
  let name = "";
  let index = 0;
  while (index < lines.length) {
    const line = lines[index];
    const fence = line.match(FENCE);
    if (fence) {
      const marker = fence[1];
      const lang = fence[2].toLowerCase();
      const body: string[] = [];
      index += 1;
      while (index < lines.length) {
        const closing = lines[index].trim();
        if (closing.startsWith(marker[0].repeat(3)) && closing.replace(/[`~]/g, "") === "") {
          break;
        }
        body.push(lines[index]);
        index += 1;
      }
      index += 1; // the closing fence
      const content = body.join("\n").replace(/\s+$/, "");
      if (content.trim()) {
        const { kind, key, title } = classify(lang, name, content);
        out.push({ key, title, kind, lang, content });
      }
      name = "";
      continue;
    }
    const heading = line.match(HEADING) ?? line.match(BOLD_LINE);
    if (heading) {
      name = cleanName(heading[1]);
    } else if (line.trim()) {
      // A prose line between a heading and its block keeps the name only when
      // it is short (a one-line caption); a paragraph starts a new context.
      if (line.trim().length > 80) name = "";
    }
    index += 1;
  }
  // Two blocks under one key in the same answer keep the later one.
  const byKey = new Map<string, ParsedItem>();
  for (const item of out) byKey.set(item.key, item);
  return out.filter((item) => byKey.get(item.key) === item);
}

/** 1-based lines of `next` that are not part of the longest common run with `prev`. */
export function changedLines(prev: string, next: string): number[] {
  const a = prev.split("\n");
  const b = next.split("\n");
  if (a.length * b.length > 250_000) {
    // Too big for the table: mark lines whose text is new.
    const seen = new Set(a.map((line) => line.trim()));
    return b.flatMap((line, i) => (seen.has(line.trim()) ? [] : [i + 1]));
  }
  const rows = a.length + 1;
  const cols = b.length + 1;
  const table = new Uint32Array(rows * cols);
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      table[i * cols + j] =
        a[i].trim() === b[j].trim()
          ? table[(i + 1) * cols + j + 1] + 1
          : Math.max(table[(i + 1) * cols + j], table[i * cols + j + 1]);
    }
  }
  const kept = new Set<number>();
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i].trim() === b[j].trim()) {
      kept.add(j);
      i += 1;
      j += 1;
    } else if (table[(i + 1) * cols + j] >= table[i * cols + j + 1]) {
      i += 1;
    } else {
      j += 1;
    }
  }
  const changed: number[] = [];
  b.forEach((line, index) => {
    if (!kept.has(index) && line.trim()) changed.push(index + 1);
  });
  return changed;
}

function capVersions(versions: ItemVersion[]): ItemVersion[] {
  if (versions.length <= MAX_VERSIONS) return versions;
  return [versions[0], ...versions.slice(versions.length - (MAX_VERSIONS - 1))];
}

function withItemFirst(items: Item[], item: Item): Item[] {
  return [item, ...items.filter((entry) => entry.key !== item.key)];
}

/** Add one version to an item, or create it. Unchanged content is a no-op. */
function addVersion(
  state: ItemsState,
  parsed: ParsedItem,
  version: Omit<ItemVersion, "changedLines">,
): { state: ItemsState; changed: boolean } {
  const existing = state.items.find((item) => item.key === parsed.key);
  if (!existing) {
    const item: Item = {
      key: parsed.key,
      title: parsed.title,
      kind: parsed.kind,
      versions: [{ ...version, changedLines: [] }],
      current: 0,
      updatedAt: version.at,
    };
    return { state: { ...state, items: [item, ...state.items] }, changed: true };
  }
  const latest = existing.versions[existing.versions.length - 1];
  if (latest && latest.content.trim() === version.content.trim()) {
    return { state, changed: false };
  }
  const versions = capVersions([
    ...existing.versions,
    {
      ...version,
      changedLines: latest ? changedLines(latest.content, version.content) : [],
    },
  ]);
  const item: Item = {
    ...existing,
    title: parsed.title || existing.title,
    kind: parsed.kind,
    versions,
    current: versions.length - 1,
    updatedAt: version.at,
  };
  return { state: { ...state, items: withItemFirst(state.items, item) }, changed: true };
}

/** Fold one answer's blocks in; the first new or changed item becomes active. */
export function applyParsed(
  state: ItemsState,
  parsed: ParsedItem[],
  at: number,
  label = "",
): ItemsState {
  let next = state;
  let firstChanged = "";
  // Reverse so the answer's first block ends up first in the list.
  for (const item of [...parsed].reverse()) {
    const result = addVersion(next, item, {
      content: item.content,
      lang: item.lang,
      label,
      line: 0,
      at,
    });
    next = result.state;
    if (result.changed) firstChanged = item.key;
  }
  if (!firstChanged) return state;
  // Prefer the first code item over a folder tree or a run block.
  const preferred =
    parsed.find(
      (item) =>
        item.kind === "code" &&
        next.items.find((entry) => entry.key === item.key)?.updatedAt === at,
    )?.key ?? firstChanged;
  return { ...next, activeKey: preferred };
}

/** A coach fix: its corrected code becomes the next version of that file's fix item. */
export function applyCoachFix(
  state: ItemsState,
  note: CoachFix | undefined,
  at: number,
): ItemsState {
  const code = typeof note?.code === "string" ? note.code.replace(/\s+$/, "") : "";
  if (!code.trim()) return state;
  const path = typeof note?.path === "string" ? note.path.trim() : "";
  const lang = typeof note?.lang === "string" ? note.lang.trim().toLowerCase() : "";
  const title = typeof note?.title === "string" ? note.title.trim() : "";
  const line = Number(note?.line) > 0 ? Number(note?.line) : 0;
  const key = `fix:${normaliseKey(path) || lang || "code"}`;
  const result = addVersion(
    state,
    {
      key,
      title: path ? `${basename(path)} fix` : "Fix",
      kind: "code",
      lang,
      content: code,
    },
    { content: code, lang, label: title, line, at },
  );
  if (!result.changed) return state;
  return { ...result.state, activeKey: key };
}

export function activeItem(state: ItemsState): Item | null {
  return (
    state.items.find((item) => item.key === state.activeKey) ??
    state.items[0] ??
    null
  );
}

export function selectItem(state: ItemsState, key: string): ItemsState {
  if (!state.items.some((item) => item.key === key)) return state;
  return { ...state, activeKey: key };
}

/** Next or previous item, wrapping around. */
export function stepItem(state: ItemsState, dir: 1 | -1): ItemsState {
  const count = state.items.length;
  if (count < 2) return state;
  const active = activeItem(state);
  const index = Math.max(
    0,
    state.items.findIndex((item) => item.key === active?.key),
  );
  const next = state.items[(index + dir + count) % count];
  return { ...state, activeKey: next.key };
}

export function selectVersion(
  state: ItemsState,
  key: string,
  index: number,
): ItemsState {
  return {
    ...state,
    activeKey: key,
    items: state.items.map((item) =>
      item.key === key
        ? {
            ...item,
            current: Math.min(Math.max(0, index), item.versions.length - 1),
          }
        : item,
    ),
  };
}

/** Older (-1) or newer (1) version of the active item; stops at the ends. */
export function stepVersion(state: ItemsState, dir: 1 | -1): ItemsState {
  const item = activeItem(state);
  if (!item) return state;
  const index = item.current + dir;
  if (index < 0 || index >= item.versions.length) return state;
  return selectVersion(state, item.key, index);
}

/** The text the Copy shortcut copies when the Code tab shows items. */
export function activeContent(state: ItemsState): string {
  const item = activeItem(state);
  return item?.versions[item.current]?.content ?? "";
}
