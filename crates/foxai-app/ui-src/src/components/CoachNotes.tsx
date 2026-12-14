import { ChevronRight, CircleCheck, CircleDot, Lightbulb, TriangleAlert } from "lucide-react";

import { cn } from "../lib/cn";
import { projectBasename, sameProjectFile } from "../lib/project";
import { noteLocation, type CoachNote, type CoachSeverity } from "../state/coach";
import { clearSelectedFile, useOverlay } from "../state/overlay";
import { StreamingMarkdown } from "./StreamingMarkdown";
import { Badge } from "./ui/Badge";

const SEVERITY: Record<
  CoachSeverity,
  { label: string; icon: typeof CircleDot; className: string }
> = {
  bug: { label: "Bug", icon: TriangleAlert, className: "text-destructive bg-destructive/10" },
  error: { label: "Error", icon: TriangleAlert, className: "text-warning bg-warning/10" },
  next: { label: "Next", icon: CircleDot, className: "text-info bg-info/10" },
  tip: { label: "Tip", icon: Lightbulb, className: "text-muted-foreground inner-surface-strong" },
};

function NoteBody({ note, collapsed }: { note: CoachNote; collapsed: boolean }): React.ReactElement {
  const severity = SEVERITY[note.severity];
  const Icon = severity.icon;
  const location = noteLocation(note);
  return (
    <article
      aria-label={`${severity.label}: ${note.title}`}
      className={cn(
        "coach-note flex flex-col gap-1 rounded-[10px] border border-border px-2.5 py-2",
        note.resolved && "opacity-60",
      )}
    >
      <div className="flex items-start gap-1.5">
        <span className={cn("mt-0.5 inline-flex shrink-0 items-center justify-center rounded-sm", severity.className)}>
          <Icon size={13} strokeWidth={1.75} aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <p className="m-0 text-sm leading-snug font-semibold text-foreground">{note.title}</p>
          {location && (
            <p className="m-0 truncate font-mono text-[11px] text-muted-foreground" data-tooltip={location}>
              {location}
            </p>
          )}
        </div>
        <Badge variant="outline" className="h-4.5 shrink-0 px-1 text-[10px] uppercase">
          {severity.label}
        </Badge>
        {note.resolved && (
          <span className="inline-flex shrink-0 items-center gap-0.5 text-[11px] text-muted-foreground">
            <CircleCheck size={12} strokeWidth={1.75} aria-hidden="true" /> Fixed
          </span>
        )}
      </div>
      {!collapsed && note.markdown && (
        <StreamingMarkdown
          text={note.markdown}
          live={false}
          withMermaid={false}
          className="markdown coach-note-body text-[13px]"
        />
      )}
    </article>
  );
}

/**
 * The coach notes stack of the Code tab (C14 §5): newest first, severity
 * coloured, with resolved notes collapsed so a long meeting stays readable.
 *
 * C15 §3: clicking a highlighted project file filters this stack to that file;
 * the "Show all" chip clears the filter. With no filter every note is shown.
 */
export function CoachNotes({ filterPath = "" }: { filterPath?: string }): React.ReactElement | null {
  const notes = useOverlay((s) => s.coachNotes);
  const filtered = filterPath
    ? notes.filter((note) => sameProjectFile(note.path, filterPath))
    : notes;
  if (!notes.length && !filterPath) return null;
  return (
    <section aria-label="Coach notes" className="mb-2 flex flex-col gap-1.5">
      {filterPath && (
        <div className="flex items-center gap-1 text-[11px] text-muted-foreground">
          <span className="min-w-0 truncate">
            Notes for <span className="font-mono text-foreground">{projectBasename(filterPath)}</span>
          </span>
          <button
            type="button"
            onClick={clearSelectedFile}
            className="ml-auto inline-flex min-h-7 shrink-0 items-center rounded-full border border-border px-2 hover:bg-foreground/6 hover:text-foreground"
          >
            Show all
          </button>
        </div>
      )}
      {!filtered.length && (
        <p className="m-0 text-xs text-muted-foreground">
          No notes for this file yet.
        </p>
      )}
      {filtered.map((note) =>
        note.resolved ? (
          <details key={note.id} className="group">
            <summary className="flex min-h-7 cursor-pointer items-center gap-1 text-[11px] text-muted-foreground">
              <ChevronRight
                size={11}
                strokeWidth={1.75}
                aria-hidden="true"
                className="transition-transform group-open:rotate-90"
              />
              Resolved: {note.title}
            </summary>
            <div className="mt-1">
              <NoteBody note={note} collapsed={false} />
            </div>
          </details>
        ) : (
          <NoteBody key={note.id} note={note} collapsed={false} />
        ),
      )}
    </section>
  );
}
