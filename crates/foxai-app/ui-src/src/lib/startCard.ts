import type { CallPrompt, MeetingsView } from "./types";

/**
 * The start card's logic, kept free of React and the DOM so it can be unit
 * tested directly: the two steps (choose, then pick a Series), the heading, the
 * Series filter and the keyboard map. `components/StartCard.tsx` renders it and
 * turns the commands into calls on the overlay store.
 */

/** Which step of the start card is showing. */
export type StartStep = "start" | "series";

/** One row of the Series step. */
export interface SeriesChoice {
  /** Folder id; empty for the "create" row. */
  id: string;
  /** The Series name, or the typed name for the "create" row. */
  name: string;
  /** True for the "+ New Series" row that creates the typed name. */
  create: boolean;
  /** Creation time of the newest meeting in the Series (0 for none). */
  usedAt: number;
  /** Meetings saved in this Series (0 for the "create" row). */
  count?: number;
  /** False when the Series' memory is turned off. */
  memory?: boolean;
}

/** "Today", "Yesterday", "3 days ago", "2 weeks ago", or "" for never. */
export function lastUsedLabel(usedAt: number, now: number = Date.now()): string {
  if (!usedAt) return "";
  // Meeting timestamps are seconds in older stores and milliseconds in newer.
  const ms = usedAt < 1e12 ? usedAt * 1000 : usedAt;
  const startOfToday = new Date(now);
  startOfToday.setHours(0, 0, 0, 0);
  const days = Math.floor((startOfToday.getTime() - ms) / 86_400_000) + 1;
  if (ms >= startOfToday.getTime()) return "Today";
  if (days <= 1) return "Yesterday";
  if (days < 7) return `${days} days ago`;
  if (days < 30) {
    const weeks = Math.floor(days / 7);
    return weeks === 1 ? "Last week" : `${weeks} weeks ago`;
  }
  const months = Math.floor(days / 30);
  return months <= 1 ? "Last month" : `${months} months ago`;
}

/** True when `call` is the offer to start listening (not the silence prompt). */
export function isCallPrompt(
  call: CallPrompt | undefined,
): call is CallPrompt {
  return Boolean(call) && call?.source !== "silence";
}

/**
 * The card's heading: the detected call, the manual listen request, or the
 * plain start. Same text as the old call-prompt card.
 */
export function startTitle(call: CallPrompt | undefined): string {
  if (!isCallPrompt(call)) return "Start a meeting";
  if (call.source === "manual") return "Start listening";
  return `${String(call.title || `${call.app || "A call"} call`)} detected`;
}

/**
 * The user's Series, most recently used first. The hidden auto folder every
 * quick meeting gets is not a Series, so it is dropped.
 */
export function seriesChoices(view: MeetingsView): SeriesChoice[] {
  const folders = Array.isArray(view.folders) ? view.folders : [];
  const meetings = Array.isArray(view.meetings) ? view.meetings : [];
  const usedAt = new Map<string, number>();
  const counts = new Map<string, number>();
  for (const meeting of meetings) {
    const id = meeting.folderId ?? "";
    if (!id) continue;
    counts.set(id, (counts.get(id) ?? 0) + 1);
    const created = Number(meeting.created) || 0;
    if (created > (usedAt.get(id) ?? 0)) usedAt.set(id, created);
  }
  return folders
    .filter((folder) => Boolean(folder.id) && !folder.auto)
    .map((folder) => ({
      id: folder.id,
      name: folder.name || "Series",
      create: false,
      usedAt: usedAt.get(folder.id) ?? 0,
      count: counts.get(folder.id) ?? 0,
      memory: folder.memory !== false,
    }))
    .sort((a, b) => b.usedAt - a.usedAt || a.name.localeCompare(b.name));
}

/**
 * The rows for the current search text: matching Series, plus a "create" row
 * when the typed name is not already one of them.
 */
export function filterSeries(
  choices: SeriesChoice[],
  query: string,
): SeriesChoice[] {
  const text = query.trim();
  const needle = text.toLowerCase();
  const matches = needle
    ? choices.filter((choice) => choice.name.toLowerCase().includes(needle))
    : choices;
  if (!needle) return matches;
  const exists = choices.some(
    (choice) => choice.name.trim().toLowerCase() === needle,
  );
  if (exists) return matches;
  return [...matches, { id: "", name: text, create: true, usedAt: 0 }];
}

/** What a key press asks the card to do. */
export type StartCommand =
  | { kind: "continue"; folderId: string }
  | { kind: "new-meeting" }
  | { kind: "series" }
  | { kind: "dismiss" }
  | { kind: "hide" }
  | { kind: "expand" }
  | { kind: "collapse" }
  | { kind: "back" }
  | { kind: "move"; delta: number }
  | { kind: "start"; id: string }
  | { kind: "create"; name: string };

/** The Series button: continue the offered Series, or pick one. */
export interface SeriesButton {
  /** `continue` runs the suggested Series; `pick` opens the Series step. */
  kind: "continue" | "pick";
  /** Button label ("Continue Weekly review" / "Series meeting"). */
  label: string;
  /** The key cap shown on the button. */
  key: string;
  /** The suggested Series' folder id (empty when there is none). */
  folderId: string;
}

/**
 * The second big button, and its shortcut.
 *
 * With a suggested Series it continues that Series on C; otherwise (and
 * whenever the user presses S) it opens the Series picker.
 */
export function seriesButton(call: CallPrompt | undefined): SeriesButton {
  const suggested = isCallPrompt(call) ? call.suggestedFolder : undefined;
  if (suggested?.id) {
    return {
      kind: "continue",
      label: `Continue ${suggested.name || "Series"}`,
      key: "C",
      folderId: suggested.id,
    };
  }
  return { kind: "pick", label: "Series meeting", key: "S", folderId: "" };
}

export interface StartKeyInput {
  step: StartStep;
  /** The press's `event.key`. */
  key: string;
  /** The call prompt, when one is up. */
  call: CallPrompt | undefined;
  /** The rows the Series step is showing (`filterSeries`). */
  choices: SeriesChoice[];
  /** The row the arrows last moved to. */
  highlight: number;
  /** True when the press landed in a text field. */
  inField: boolean;
  /** True while the overlay is expanded (the links row and settings). */
  expanded: boolean;
}

/** Keys that still work while the Series search field has focus. */
const FIELD_KEYS = ["Escape", "ArrowUp", "ArrowDown", "Enter"];

/**
 * Map a key press to a command, or `null` when the key does nothing here.
 *
 * Fields keep their own keys: only the search field's Escape / arrows / Enter
 * reach the card. Esc collapses the overlay first when it is expanded, then
 * dismisses the call prompt, then hides the window; N starts a quick meeting, C
 * continues the suggested Series, S (or F) opens the Series picker and E
 * toggles the expanded state.
 */
export function startKeyCommand(input: StartKeyInput): StartCommand | null {
  const { step, key, call, choices, highlight, inField, expanded } = input;
  if (inField && !(step === "series" && FIELD_KEYS.includes(key))) {
    return null;
  }

  if (step === "series") {
    if (key === "Escape") return { kind: "back" };
    if (key === "ArrowDown") return { kind: "move", delta: 1 };
    if (key === "ArrowUp") return { kind: "move", delta: -1 };
    if (key === "Enter") {
      const choice = choices[highlight];
      if (!choice) return null;
      return choice.create
        ? { kind: "create", name: choice.name }
        : { kind: "start", id: choice.id };
    }
    return null;
  }

  const callUp = isCallPrompt(call);
  if (key === "Escape") {
    if (expanded) return { kind: "collapse" };
    return callUp ? { kind: "dismiss" } : { kind: "hide" };
  }
  if (key === "n" || key === "N") return { kind: "new-meeting" };
  if ((key === "c" || key === "C") && callUp && call?.suggestedFolder?.id) {
    return { kind: "continue", folderId: call.suggestedFolder.id };
  }
  if (key === "e" || key === "E") {
    return expanded ? { kind: "collapse" } : { kind: "expand" };
  }
  if (["s", "S", "f", "F"].includes(key)) return { kind: "series" };
  return null;
}

/** Move the highlighted row, wrapping at both ends. */
export function nextHighlight(
  index: number,
  delta: number,
  count: number,
): number {
  if (count <= 0) return 0;
  return ((index + delta) % count + count) % count;
}
