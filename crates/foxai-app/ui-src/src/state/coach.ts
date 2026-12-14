/**
 * Code-coach notes (C14 §5) for the Code tab.
 *
 * `coach.note` adds a note at the top (newest first); `coach.resolved` marks it
 * resolved in place, so a fixed issue collapses where the reader last saw it.
 * The notes are display state only: the server owns the session's note list.
 */

export type CoachSeverity = "bug" | "error" | "next" | "tip";

export interface CoachNote {
  id: string;
  turnId: string;
  severity: CoachSeverity;
  title: string;
  /** File the note is about, relative to the project (empty when unknown). */
  path: string;
  /** Line in that file, 0 when unknown. */
  line: number;
  markdown: string;
  resolved: boolean;
}

export interface CoachNotePayload {
  id?: unknown;
  turn_id?: unknown;
  severity?: unknown;
  title?: unknown;
  path?: unknown;
  line?: unknown;
  markdown?: unknown;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function severityOf(value: unknown): CoachSeverity {
  const severity = text(value).toLowerCase();
  return severity === "bug" || severity === "error" || severity === "next" || severity === "tip"
    ? severity
    : "tip";
}

/** Add or refresh one note; the newest note sits at index 0. */
export function applyCoachNote(notes: CoachNote[], payload: CoachNotePayload | undefined): CoachNote[] {
  const id = text(payload?.id);
  if (!id) return notes;
  const note: CoachNote = {
    id,
    turnId: text(payload?.turn_id),
    severity: severityOf(payload?.severity),
    title: text(payload?.title),
    path: text(payload?.path),
    line: Number(payload?.line) > 0 ? Number(payload?.line) : 0,
    markdown: text(payload?.markdown),
    resolved: false,
  };
  if (!note.title && !note.markdown) return notes;
  const existing = notes.findIndex((entry) => entry.id === id);
  if (existing === -1) return [note, ...notes];
  return notes.map((entry, index) =>
    index === existing ? { ...note, resolved: entry.resolved } : entry,
  );
}

/** Mark one note resolved (it stays in place, collapsed). */
export function applyCoachResolved(notes: CoachNote[], id: string): CoachNote[] {
  if (!id) return notes;
  return notes.map((note) => (note.id === id ? { ...note, resolved: true } : note));
}

/** The note count still open (for the Code tab badge). */
export function openCoachNotes(notes: CoachNote[]): number {
  return notes.filter((note) => !note.resolved).length;
}

/** `path:line` for a note, or just the path, or empty. */
export function noteLocation(note: CoachNote): string {
  if (!note.path) return "";
  return note.line > 0 ? `${note.path}:${note.line}` : note.path;
}
