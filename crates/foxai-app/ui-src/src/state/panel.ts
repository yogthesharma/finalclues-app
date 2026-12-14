/**
 * Panel history (C15 §1).
 *
 * The server owns the archive: `panel.history` carries the full list, newest
 * first, after every change. The app only normalizes it for the "Earlier" menu
 * and keeps the raw item so `panel.restore` can echo it back untouched.
 */

export type PanelView =
  | "board"
  | "code"
  | "project"
  | "intro"
  | "story"
  | "qa"
  | string;

export interface PanelHistoryItem {
  /** Archive item id. */
  id: string;
  /** Short topic title, empty when the server did not send one. */
  title: string;
  /** Where the archived panel belonged (`board`, `code`, …). */
  view: PanelView;
  /** Turn that produced it. */
  turnId: string;
  /** The full server item, preserved for `panel.restore`. */
  raw: unknown;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** Normalize one server archive item; `null` when it has no id. */
export function normalizePanelItem(raw: unknown): PanelHistoryItem | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const id = text(record.id);
  if (!id) return null;
  return {
    id,
    title: text(record.title).trim(),
    view: text(record.view).trim().toLowerCase(),
    turnId: text(record.turn_id),
    raw,
  };
}

/** Replace the local archive with a `panel.history` payload. */
export function applyPanelHistory(
  _current: PanelHistoryItem[],
  payload: { items?: unknown } | undefined,
): PanelHistoryItem[] {
  const items = Array.isArray(payload?.items) ? payload.items : [];
  const seen = new Set<string>();
  const out: PanelHistoryItem[] = [];
  for (const raw of items) {
    const item = normalizePanelItem(raw);
    if (!item || seen.has(item.id)) continue;
    seen.add(item.id);
    out.push(item);
  }
  return out;
}

/** A readable label for a view, used next to its icon. */
export function panelViewLabel(view: PanelView): string {
  switch (view) {
    case "board":
      return "Design";
    case "code":
      return "Code";
    case "project":
      return "Project";
    case "intro":
      return "Intro";
    case "story":
      return "Story";
    case "qa":
      return "Notes";
    default:
      return view ? view.charAt(0).toUpperCase() + view.slice(1) : "Topic";
  }
}
