/**
 * The Code tab's project view (C15 §3): the folder tree, file mentions and the
 * commands strip.
 *
 * Everything here is pure except the read-only file preview: the tree is built
 * from the file list `workspace.sync` already sent, mentions are matched
 * against that list and commands are read out of markdown. The app never
 * rescans the folder.
 */

import { invoke } from "./bridge";

export interface ProjectTreeNode {
  /** Last path segment. */
  name: string;
  /** Full relative path (`src/api/list.py`). */
  path: string;
  /** True for a folder. */
  dir: boolean;
  /** Sorted children (folders first, then files). */
  children: ProjectTreeNode[];
}

export interface ProjectNoteLike {
  /** File the note is about, relative to the project. */
  path: string;
  /** Line in that file, 0 when unknown. */
  line: number;
  /** Short note title, used as the one-line reason. */
  title: string;
}

export interface ProjectHighlight {
  /** File the highlight belongs to. */
  path: string;
  /** Line named by the note or the text, 0 when unknown. */
  line: number;
  /** One short reason, from the note title or a generic answer reason. */
  reason: string;
  /** True when a coach note (not just the answer text) named the file. */
  fromNote: boolean;
}

export interface ProjectCommand {
  /** The command line(s), already trimmed and de-duplicated. */
  command: string;
  /** Where it was found (`note` or `answer`). */
  source: "note" | "answer";
}

/** One shared project file's text, as the session's preview command returns it. */
export interface ProjectFileText {
  /** The file's path, relative to the project. */
  path: string;
  /** The file's text, capped by the Rust side (200 KiB / 4000 lines). */
  text: string;
  /** True when the text was cut to those caps. */
  truncated: boolean;
  /** The highlighter language for the extension (`python`, `rust`, …). */
  language: string;
}

/** Normalize a server/tree path to `a/b/c` without a leading `./`. */
export function normalizeProjectPath(path: unknown): string {
  return String(path ?? "")
    .trim()
    .replace(/\\/g, "/")
    .replace(/^\.\//, "")
    .replace(/^\/+/, "")
    .replace(/\/+$/, "");
}

/** The last segment of a path. */
export function projectBasename(path: string): string {
  const parts = normalizeProjectPath(path).split("/").filter(Boolean);
  return parts[parts.length - 1] ?? "";
}

/** True when two paths name the same file (exact, or the same basename). */
export function sameProjectFile(left: string, right: string): boolean {
  const a = normalizeProjectPath(left);
  const b = normalizeProjectPath(right);
  if (!a || !b) return false;
  if (a === b) return true;
  const leftBase = projectBasename(a);
  return leftBase !== "" && leftBase.toLowerCase() === projectBasename(b).toLowerCase();
}

function compareNodes(left: ProjectTreeNode, right: ProjectTreeNode): number {
  if (left.dir !== right.dir) return left.dir ? -1 : 1;
  return left.name.localeCompare(right.name, undefined, { sensitivity: "base" });
}

function sortNodes(nodes: ProjectTreeNode[]): void {
  nodes.sort(compareNodes);
  for (const node of nodes) sortNodes(node.children);
}

/**
 * Build the collapsible folder tree from the synced file list.
 *
 * Directories are implied by the paths; a path that is also a prefix of
 * another path becomes a folder. Duplicate and empty paths are ignored.
 */
export function buildProjectTree(paths: string[]): ProjectTreeNode[] {
  const root: ProjectTreeNode[] = [];
  const dirs = new Map<string, ProjectTreeNode>();
  const files = new Set<string>();

  for (const raw of Array.isArray(paths) ? paths : []) {
    const path = normalizeProjectPath(raw);
    if (!path || files.has(path)) continue;
    const parts = path.split("/").filter(Boolean);
    if (!parts.length) continue;
    let level = root;
    for (let index = 0; index < parts.length - 1; index += 1) {
      const dirPath = parts.slice(0, index + 1).join("/");
      let node = dirs.get(dirPath);
      if (!node) {
        node = { name: parts[index], path: dirPath, dir: true, children: [] };
        dirs.set(dirPath, node);
        level.push(node);
      }
      level = node.children;
    }
    files.add(path);
    level.push({
      name: parts[parts.length - 1],
      path,
      dir: false,
      children: [],
    });
  }

  sortNodes(root);
  return root;
}

function isPathCharacter(character: string): boolean {
  return /[A-Za-z0-9_-]/.test(character);
}

/** True when `needle` appears in `text` at a path boundary. */
function mentions(text: string, needle: string): boolean {
  if (!needle) return false;
  let from = 0;
  while (from <= text.length) {
    const at = text.indexOf(needle, from);
    if (at === -1) return false;
    const before = at > 0 ? text[at - 1] : "";
    const after = text[at + needle.length] ?? "";
    if (!isPathCharacter(before) && !isPathCharacter(after)) return true;
    from = at + 1;
  }
  return false;
}

/** The `:line` that follows a mention of `needle`, 0 when absent. */
function lineAt(text: string, needle: string): number {
  if (!needle) return 0;
  let from = 0;
  while (from <= text.length) {
    const at = text.indexOf(needle, from);
    if (at === -1) return 0;
    const match = /^:(\d{1,6})\b/.exec(text.slice(at + needle.length));
    if (match) return Number(match[1]);
    from = at + 1;
  }
  return 0;
}

function basenameOwners(paths: string[]): Map<string, string | null> {
  const owners = new Map<string, string | null>();
  for (const path of paths) {
    const base = projectBasename(path).toLowerCase();
    if (!base) continue;
    if (!owners.has(base)) owners.set(base, path);
    else owners.set(base, null);
  }
  return owners;
}

/** Resolve a note path against the tree (exact, unique basename or suffix). */
export function resolveTreePath(path: string, paths: string[]): string {
  const normalized = normalizeProjectPath(path);
  if (!normalized) return "";
  const exact = paths.find((candidate) => candidate === normalized);
  if (exact) return exact;
  const base = projectBasename(normalized).toLowerCase();
  const owners = basenameOwners(paths);
  const unique = owners.get(base);
  if (unique) return unique;
  const suffix = `/${normalized.toLowerCase()}`;
  return (
    paths.find((candidate) => candidate.toLowerCase().endsWith(suffix)) ?? ""
  );
}

/**
 * Highlight the files named in coach notes and in the current answer text.
 *
 * A full relative path wins; otherwise a basename highlights its file only when
 * it is unique in the tree, so "index.ts" never lights up the whole project.
 * A note's reason and line win over a bare mention in the answer.
 */
export function projectHighlights(
  paths: string[],
  notes: ProjectNoteLike[],
  text: string,
): Record<string, ProjectHighlight> {
  const tree = paths
    .map(normalizeProjectPath)
    .filter((path): path is string => Boolean(path));
  const found: Record<string, ProjectHighlight> = {};
  const owners = basenameOwners(tree);
  const body = String(text ?? "");

  for (const note of notes) {
    const path = resolveTreePath(note.path, tree);
    if (!path || found[path]?.fromNote) continue;
    found[path] = {
      path,
      line: note.line > 0 ? note.line : lineAt(body, projectBasename(path)),
      reason: String(note.title ?? "").trim(),
      fromNote: true,
    };
  }

  for (const path of tree) {
    const existing = found[path];
    const base = projectBasename(path);
    const uniqueBase = owners.get(base.toLowerCase()) === path;
    const byPath = mentions(body, path);
    const byBase = !byPath && uniqueBase && mentions(body, base);
    if (!byPath && !byBase) continue;
    const line = byPath ? lineAt(body, path) : lineAt(body, base);
    if (existing) {
      if (existing.line === 0 && line > 0) existing.line = line;
      continue;
    }
    found[path] = {
      path,
      line,
      reason: "Mentioned in the answer",
      fromNote: false,
    };
  }

  return found;
}

const FENCED_SHELL =
  /```(?:bash|sh|shell|zsh)\b[^\n]*\r?\n([\s\S]*?)```/gi;
const DOLLAR_LINE = /^[ \t]*\$[ \t]+(.+)$/gm;

/** Split a fenced block into commands, joining `\` continuations. */
function blockCommands(block: string): string[] {
  const out: string[] = [];
  let current = "";
  for (const rawLine of block.split(/\r?\n/)) {
    const line = rawLine.replace(/^[ \t]+/, "").replace(/[ \t]+$/, "");
    if (!line || line.startsWith("#")) {
      if (!current) continue;
    }
    current = current ? `${current}\n${line}` : line;
    if (!current.endsWith("\\")) {
      const command = current.replace(/\\\n/g, " ").replace(/\s+/g, " ").trim();
      if (command) out.push(command);
      current = "";
    }
  }
  const tail = current.replace(/\\\n/g, " ").replace(/\s+/g, " ").trim();
  if (tail) out.push(tail);
  return out;
}

/**
 * Extract shell commands from markdown, newest source first.
 *
 * Fenced `bash`/`sh`/`shell`/`zsh` blocks and `$ `-prefixed lines are read.
 * Sources are given newest first; the first occurrence of a command wins, so
 * a command repeated in a note and the answer appears once.
 */
export function extractCommands(
  sources: { text: string; source: ProjectCommand["source"] }[],
): ProjectCommand[] {
  const seen = new Set<string>();
  const out: ProjectCommand[] = [];
  for (const entry of sources) {
    const text = String(entry.text ?? "");
    const commands: string[] = [];
    FENCED_SHELL.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = FENCED_SHELL.exec(text)) !== null) {
      commands.push(...blockCommands(match[1] ?? ""));
    }
    DOLLAR_LINE.lastIndex = 0;
    while ((match = DOLLAR_LINE.exec(text)) !== null) {
      const command = String(match[1] ?? "").trim();
      if (command) commands.push(command);
    }
    for (const command of commands) {
      const key = command.replace(/\s+/g, " ").trim();
      if (!key || seen.has(key)) continue;
      seen.add(key);
      out.push({ command: key, source: entry.source });
    }
  }
  return out;
}

/**
 * Read one shared project file for the Code tab's read-only preview (C15 §3).
 *
 * The text comes from the scanner's in-memory copy of the last sync, never a
 * fresh read of the folder: a file the scan skipped stays unreadable here, and
 * a path outside the project is refused by the session.
 */
export function projectFileText(path: unknown): Promise<ProjectFileText> {
  return invoke<ProjectFileText>("project_file_text", {
    path: normalizeProjectPath(path),
  });
}
