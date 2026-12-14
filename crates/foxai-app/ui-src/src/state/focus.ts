/**
 * Tab focus requests for the meeting's answer details.
 *
 * The tabs keep their latest content, and selecting a tab by hand must stick.
 * So only content that *starts* a topic asks the view to switch tabs: a new
 * design board, a board restored from the Earlier menu or a new primary
 * answer. `seq` makes each request distinct, so a repeated request for the tab
 * already shown is a no-op and an effect keyed on it only runs once per ask.
 */

import { activeBoard, type BoardState } from "./board";
import type { TabName } from "./overlay";

/** A pending "show this tab" request. */
export interface FocusRequest {
  name: TabName;
  /** Monotonic request number; the view reacts to a change. */
  seq: number;
}

function isTabName(value: string): value is TabName {
  return value === "design" || value === "code" || value === "notes";
}

/** The next focus request, numbered after the previous one. */
export function focusRequest(
  previous: FocusRequest | null,
  name: TabName,
): FocusRequest {
  return { name, seq: (previous?.seq ?? 0) + 1 };
}

/**
 * Whether a board frame brings a new board worth showing.
 *
 * Only a frame that makes a board active where none was (a new topic, a
 * restore or the first board of the call), or that activates a different board,
 * asks for the Design tab. Incremental `board.ops` on the board already shown
 * never steal focus.
 */
export function shouldFocusDesign(
  before: BoardState,
  after: BoardState,
  created = false,
): boolean {
  if (activeBoard(after) === null) return false;
  return created || activeBoard(before) === null || before.active !== after.active;
}

/**
 * The tab a window frame names.
 *
 * The primary `view` wins, mapped the same way the router fills the tabs
 * (`workflow` → Design, `code`/`project` → Code, anything else → Notes); the
 * frame's `tab` hint is the fallback for servers that only send it.
 */
export function windowFocusTab(view: unknown, tab: unknown): TabName {
  const name = String(view ?? "").trim().toLowerCase();
  if (name === "workflow") return "design";
  if (name === "code" || name === "project") return "code";
  const hint = String(tab ?? "").trim().toLowerCase();
  return isTabName(hint) ? hint : "notes";
}
