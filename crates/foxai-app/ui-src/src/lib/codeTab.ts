/**
 * The Code tab's project workspace helpers (C15 §3).
 *
 * Everything here is pure: the flattened tree, the per-file status markers,
 * the auto-select rule, the coach status line, the inline note split and the
 * "suggested change" fences read out of the code-window markdown. The view
 * components only render what these return.
 */

import type { CoachNote } from "../state/coach";
import {
  normalizeProjectPath,
  projectBasename,
  resolveTreePath,
  type ProjectHighlight,
  type ProjectTreeNode,
} from "./project";

export interface TreeRow {
  node: ProjectTreeNode;
  depth: number;
}

export type CodeTabMode = "project" | "answer" | "empty";

/**
 * Which Code tab body to render: the project workspace wins whenever a folder
 * is shared, so the answer prose (and its general instructions) is never
 * rendered there; the Say panel already carries it.
 */
export function codeTabMode(connected: boolean, hasText: boolean): CodeTabMode {
  if (connected) return "project";
  return hasText ? "answer" : "empty";
}

function isCollapsed(collapsed: Set<string> | string[], path: string): boolean {
  return collapsed instanceof Set ? collapsed.has(path) : collapsed.includes(path);
}

/** Flatten the tree into the rows currently visible (folders respect collapse). */
export function flatTreeRows(
  tree: ProjectTreeNode[],
  collapsed: Set<string> | string[] = [],
): TreeRow[] {
  const rows: TreeRow[] = [];
  const walk = (nodes: ProjectTreeNode[], depth: number) => {
    for (const node of nodes) {
      rows.push({ node, depth });
      if (node.dir && !isCollapsed(collapsed, node.path)) {
        walk(node.children, depth + 1);
      }
    }
  };
  walk(tree, 0);
  return rows;
}

/**
 * The folders that must stay open so every changed or highlighted file is
 * visible. Auto-expansion wins over the user's collapsed set.
 */
export function autoExpandFolders(
  tree: ProjectTreeNode[],
  changed: string[],
  highlights: Record<string, ProjectHighlight | undefined>,
): Set<string> {
  const changedSet = new Set(changed.map(normalizeProjectPath));
  const open = new Set<string>();
  const walk = (nodes: ProjectTreeNode[], ancestors: string[]) => {
    for (const node of nodes) {
      if (node.dir) {
        walk(node.children, [...ancestors, node.path]);
        continue;
      }
      const path = normalizeProjectPath(node.path);
      if (!changedSet.has(path) && !highlights[path]) continue;
      for (const folder of ancestors) open.add(folder);
    }
  };
  walk(tree, []);
  return open;
}

export interface TreeStatus {
  /** Changed after the meeting's baseline scan. */
  changed: boolean;
  /** Named by a coach note or by the agent's answer. */
  highlighted: boolean;
  /** Open (unresolved) coach notes for this file. */
  noteCount: number;
}

export interface TreeStatuses {
  changed: Set<string>;
  highlighted: Set<string>;
  noteCounts: Map<string, number>;
}

/** Build the per-file markers the tree shows, resolving note paths once. */
export function treeStatuses(
  files: string[],
  changed: string[],
  highlights: Record<string, ProjectHighlight | undefined>,
  notes: CoachNote[],
): TreeStatuses {
  const known = new Set(files.map(normalizeProjectPath));
  const changedSet = new Set(
    changed.map(normalizeProjectPath).filter((path) => known.has(path)),
  );
  const highlighted = new Set(
    Object.keys(highlights)
      .map(normalizeProjectPath)
      .filter((path) => known.has(path)),
  );
  const noteCounts = new Map<string, number>();
  for (const note of notes) {
    if (note.resolved || !note.path) continue;
    const path = resolveTreePath(note.path, files);
    if (!path) continue;
    noteCounts.set(path, (noteCounts.get(path) ?? 0) + 1);
  }
  return { changed: changedSet, highlighted, noteCounts };
}

/** The file a fresh look should open first: newest note, then change, then highlight. */
export function autoSelectCandidate(
  notes: CoachNote[],
  changed: string[],
  highlights: Record<string, ProjectHighlight | undefined>,
  files: string[],
): string {
  for (const note of notes) {
    if (note.resolved || !note.path) continue;
    const path = resolveTreePath(note.path, files);
    if (path) return path;
  }
  const changedPath = changed.map(normalizeProjectPath).find(Boolean);
  if (changedPath) return changedPath;
  return Object.keys(highlights)
    .map(normalizeProjectPath)
    .find(Boolean) ?? "";
}

export interface AutoSelectInput {
  /** The file the coach just pointed at (empty for none). */
  candidate: string;
  /** The file currently open. */
  selectedFile: string;
  /** When the user last picked a file, 0 for an automatic pick. */
  selectedAt: number;
  /** Current time in ms. */
  now: number;
  /** How long a manual pick wins. */
  manualWindowMs?: number;
}

export const MANUAL_SELECTION_MS = 20_000;

/**
 * The file to open automatically, or "" when the reader's own pick still wins.
 * A manual pick holds for 20 s; an automatic pick can be replaced at once.
 */
export function autoSelectTarget(input: AutoSelectInput): string {
  const candidate = normalizeProjectPath(input.candidate);
  if (!candidate || candidate === input.selectedFile) return "";
  const window = input.manualWindowMs ?? MANUAL_SELECTION_MS;
  if (
    input.selectedFile &&
    input.selectedAt > 0 &&
    input.now - input.selectedAt < window
  ) {
    return "";
  }
  return candidate;
}

export interface SplitCoachNotes {
  /** Open notes with a project path, grouped by the resolved tree path. */
  byFile: Record<string, CoachNote[]>;
  /** Open notes without a path (or with one that no file matches). */
  general: CoachNote[];
  /** Resolved notes, newest first. */
  done: CoachNote[];
}

export function splitCoachNotes(
  notes: CoachNote[],
  files: string[],
): SplitCoachNotes {
  const byFile: Record<string, CoachNote[]> = {};
  const general: CoachNote[] = [];
  const done: CoachNote[] = [];
  for (const note of notes) {
    if (note.resolved) {
      done.push(note);
      continue;
    }
    const path = note.path ? resolveTreePath(note.path, files) : "";
    if (!path) {
      general.push(note);
      continue;
    }
    byFile[path] = [...(byFile[path] ?? []), note];
  }
  return { byFile, general, done };
}

/** Notes for one line, with file-level notes (line 0) kept separately. */
export function notesForLine(
  notes: CoachNote[],
  line: number,
): CoachNote[] {
  return notes.filter((note) => (note.line > 0 ? note.line : 0) === line);
}

/** "just now", "12 s ago", "3 min ago", "2 h ago"; empty when there is no stamp. */
export function reviewAgeLabel(now: number, at: number): string {
  if (!at || at <= 0) return "";
  const seconds = Math.max(0, Math.floor((now - at) / 1000));
  if (seconds < 5) return "just now";
  if (seconds < 60) return `${seconds} s ago`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  return `${Math.floor(minutes / 60)} h ago`;
}

export interface CoachStatusInput {
  watching: boolean;
  changedCount: number;
  lastReviewAt: number;
  now: number;
}

/** The one-line status under the commands strip. */
export function coachStatusLine(input: CoachStatusInput): string {
  const parts: string[] = [];
  if (input.watching) parts.push("Coach is watching");
  const changed = Math.max(0, input.changedCount);
  if (changed > 0) {
    parts.push(`${changed} file${changed === 1 ? "" : "s"} changed`);
  }
  const age = reviewAgeLabel(input.now, input.lastReviewAt);
  if (age) parts.push(`last review ${age}`);
  return parts.join(" · ");
}

export interface SuggestedChange {
  /** The project file the fence names, resolved against the tree. */
  path: string;
  /** Line the fence named (`path:12`), 0 when unknown. */
  line: number;
  /** Fence language, inferred from the path when the fence omits it. */
  language: string;
  /** The fence's code, already trimmed of the trailing newline. */
  code: string;
}

const FENCED = /^[ \t]*```([^\n`]*)\r?\n([\s\S]*?)^[ \t]*```[ \t]*$/gm;

const LANGUAGE_BY_EXTENSION: Record<string, string> = {
  c: "c",
  cc: "cpp",
  cpp: "cpp",
  css: "css",
  go: "go",
  h: "c",
  hpp: "cpp",
  html: "html",
  java: "java",
  js: "javascript",
  json: "json",
  jsx: "javascript",
  md: "markdown",
  py: "python",
  rb: "ruby",
  rs: "rust",
  sh: "bash",
  sql: "sql",
  ts: "typescript",
  tsx: "typescript",
  yaml: "yaml",
  yml: "yaml",
};

function languageFromPath(path: string): string {
  const base = projectBasename(path).toLowerCase();
  const extension = base.includes(".") ? base.split(".").pop() ?? "" : "";
  return LANGUAGE_BY_EXTENSION[extension] ?? "";
}

function cleanToken(token: string): string {
  return token
    .replace(/^[`'"([{*_~]+/, "")
    .replace(/[`'"\])},.;:*_~]+$/, "");
}

/** `src/app.ts:12` -> `{ path, line }`; other spellings keep line 0. */
function pathAndLine(token: string): { path: string; line: number } {
  const value = cleanToken(token);
  const match = /^(.*?):(\d{1,6})$/.exec(value);
  if (match && match[1] && !/^[A-Za-z]$/.test(match[1])) {
    return { path: match[1], line: Number(match[2]) };
  }
  return { path: value, line: 0 };
}

/** The first token of `text` that names a file in the tree. */
function resolveToken(
  text: string,
  files: string[],
): { path: string; line: number } | null {
  for (const token of text.split(/\s+/)) {
    if (!token.trim()) continue;
    const candidate = pathAndLine(token);
    if (!candidate.path) continue;
    const path = resolveTreePath(candidate.path, files);
    if (path) return { path, line: candidate.line };
  }
  return null;
}

/**
 * Read fenced code blocks that name a project file, for the viewer's
 * "Suggested change" blocks.
 *
 * The fence info may carry the path (` ```ts src/app.ts `) or the line just
 * before the fence may (`Update `src/app.ts`: `). Prose around them is not
 * returned: the Code tab drops the answer text once a project is connected.
 */
export function extractSuggestedChanges(
  markdown: string,
  files: string[],
): SuggestedChange[] {
  const source = String(markdown ?? "");
  if (!source || !files.length) return [];
  const out: SuggestedChange[] = [];
  const seen = new Set<string>();
  let lastEnd = 0;
  FENCED.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = FENCED.exec(source)) !== null) {
    const info = (match[1] ?? "").trim();
    const code = (match[2] ?? "").replace(/\r?\n$/, "");
    if (!code.trim()) {
      lastEnd = FENCED.lastIndex;
      continue;
    }
    let named = resolveToken(info, files);
    if (!named && info) {
      // ` ```title="x" ` or another fence label: try each token individually.
      named = resolveToken(info.replace(/=/g, " "), files);
    }
    if (!named) {
      const before = source.slice(lastEnd, match.index).trimEnd();
      const lines = before.split(/\r?\n/);
      for (let index = lines.length - 1; index >= Math.max(0, lines.length - 2); index -= 1) {
        const line = lines[index].trim();
        if (!line) continue;
        named = resolveToken(line, files);
        if (named) break;
      }
    }
    lastEnd = FENCED.lastIndex;
    if (!named) continue;
    const key = `${named.path}\n${code}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const language = languageFromPath(named.path);
    out.push({ path: named.path, line: named.line, language, code });
  }
  return out;
}
