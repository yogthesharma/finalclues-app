/**
 * The Code tab's project tree store (C15 §3).
 *
 * The Rust session owns the scanned file list; this store only mirrors the
 * `project-files` / `project-active-file` events and the `project_tree`
 * command. Selecting a file lives in the overlay store because the notes
 * filter reads it too.
 */

import { invoke } from "../lib/bridge";
import { buildProjectTree, type ProjectTreeNode } from "../lib/project";
import { createStore, useStore } from "./store";

export interface ProjectTreeState {
  /** True while a folder is shared. */
  active: boolean;
  /** Folder name, never the absolute path. */
  name: string;
  /** Absolute folder path, used to build editor URLs. */
  root: string;
  /** Every synced relative path. */
  files: string[];
  /** Paths that changed after the meeting's baseline scan, most recent first. */
  changed: string[];
  /** The collapsible tree built from `files`. */
  tree: ProjectTreeNode[];
  /** File the editor shows, relative to the folder. */
  activeFile: string;
  /** Caret line the editor title named, 0 when unknown. */
  activeLine: number;
  /** Editor family for Open (`vscode`, `cursor`, `windsurf`, `idea`, …). */
  editor: string;
  /** Bumped on every `project-files` frame, so the preview can refresh. */
  revision: number;
  /** True once the command answered at least once. */
  loaded: boolean;
}

const EMPTY: ProjectTreeState = {
  active: false,
  name: "",
  root: "",
  files: [],
  changed: [],
  tree: [],
  activeFile: "",
  activeLine: 0,
  editor: "vscode",
  revision: 0,
  loaded: false,
};

export const projectStore = createStore<ProjectTreeState>({ ...EMPTY });

export function useProject(): ProjectTreeState {
  return useStore(projectStore, (state) => state);
}

function strings(value: unknown): string[] {
  return Array.isArray(value)
    ? value.map((entry) => String(entry ?? "")).filter(Boolean)
    : [];
}

/** Apply a `project-files` payload (the session's scanned file list). */
export function applyProjectFiles(payload: unknown): void {
  if (!payload || typeof payload !== "object") return;
  const record = payload as Record<string, unknown>;
  const active = record.active === true;
  if (!active) {
    projectStore.set(() => ({ ...EMPTY, loaded: true }));
    return;
  }
  const files = strings(record.files);
  const changed = strings(record.changed);
  projectStore.set((state) => ({
    ...state,
    active: true,
    name: String(record.name ?? ""),
    root: String(record.root ?? state.root),
    files,
    changed,
    tree: buildProjectTree(files),
    activeFile:
      typeof record.activeFile === "string" ? record.activeFile : state.activeFile,
    activeLine: Number(record.activeLine) > 0 ? Number(record.activeLine) : state.activeLine,
    revision: state.revision + 1,
    loaded: true,
  }));
}

/** Apply a `project-active-file` payload. */
export function applyProjectActiveFile(payload: unknown): void {
  if (!payload || typeof payload !== "object") return;
  const record = payload as Record<string, unknown>;
  const path = String(record.path ?? "");
  const line = Number(record.line) > 0 ? Number(record.line) : 0;
  projectStore.set((state) =>
    state.active
      ? { ...state, activeFile: path, activeLine: line }
      : state,
  );
}

/** Load the current tree (called when the Project view mounts). */
export function loadProjectTree(): Promise<void> {
  return invoke<ProjectTreeState>("project_tree")
    .then((tree) => {
      if (!tree || typeof tree !== "object") return;
      const files = strings(tree.files);
      const revision = projectStore.peek().revision;
      projectStore.set(() => ({
        active: Boolean(tree.active),
        name: String(tree.name ?? ""),
        root: String(tree.root ?? ""),
        files,
        changed: strings(tree.changed),
        tree: buildProjectTree(files),
        activeFile: String(tree.activeFile ?? ""),
        activeLine: Number(tree.activeLine) > 0 ? Number(tree.activeLine) : 0,
        editor: String(tree.editor ?? "vscode") || "vscode",
        revision,
        loaded: true,
      }));
    })
    .catch(() => {
      projectStore.set((state) => ({ ...state, loaded: true }));
    });
}

/** Forget the tree (a new meeting, a disconnect or a panel switch). */
export function resetProject(): void {
  projectStore.set(() => ({ ...EMPTY }));
}

/** Open one file in the detected editor at `line`; nothing is ever written. */
export function openProjectFile(path: string, line = 0): void {
  void invoke("open_project_file", { path, line: line > 0 ? line : null }).catch((error) => {
    console.warn("[overlay] open project file failed", error);
  });
}
