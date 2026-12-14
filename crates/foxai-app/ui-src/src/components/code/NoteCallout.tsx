import {
  ChevronRight,
  CircleCheck,
} from "lucide-react";

import { cn } from "../../lib/cn";
import { noteLocation, type CoachNote, type CoachSeverity } from "../../state/coach";
import { StreamingMarkdown } from "../StreamingMarkdown";

const SEVERITY: Record<
  CoachSeverity,
  { label: string; dot: string }
> = {
  bug: { label: "Bug", dot: "bg-destructive" },
  error: { label: "Error", dot: "bg-warning" },
  next: { label: "Next", dot: "bg-info" },
  tip: { label: "Tip", dot: "bg-muted-foreground" },
};

/**
 * One coach note, as a compact callout: a severity dot, the title, and the
 * note's markdown behind a disclosure. Used inline under a code line and in
 * the pathless notes rail, so both surfaces read the same.
 */
export function NoteCallout({
  note,
  showLocation = false,
}: {
  note: CoachNote;
  /** Show `path:line` under the title (for the general rail). */
  showLocation?: boolean;
}): React.ReactElement {
  const severity = SEVERITY[note.severity];
  const location = showLocation ? noteLocation(note) : "";
  return (
    <details
      className={cn(
        "code-note group min-w-0 rounded-[6px] border border-border",
        note.resolved && "opacity-70",
      )}
    >
      <summary className="flex min-h-7 cursor-default list-none items-center gap-1.5 px-2 py-1 [&::-webkit-details-marker]:hidden">
        <span
          className={cn("size-1.5 shrink-0 rounded-full", severity.dot)}
          data-tooltip={severity.label}
          aria-label={severity.label}
        />
        <span
          className={cn(
            "min-w-0 flex-1 truncate text-base font-medium",
            note.resolved ? "text-muted-foreground" : "text-foreground",
          )}
        >
          {note.title || severity.label}
        </span>
        {location && (
          <span
            className="shrink-0 truncate font-mono text-sm text-muted-foreground"
            data-tooltip={location}
          >
            {location}
          </span>
        )}
        {note.resolved && (
          <CircleCheck
            size={12}
            strokeWidth={1.75}
            aria-hidden="true"
            className="shrink-0 text-success-foreground"
          />
        )}
        {note.markdown && (
          <ChevronRight
            size={12}
            strokeWidth={1.75}
            aria-hidden="true"
            className="shrink-0 text-muted-foreground transition-transform duration-150 ease-[cubic-bezier(.2,.8,.2,1)] group-open:rotate-90"
          />
        )}
      </summary>
      {note.markdown && (
        <div className="border-t border-border px-2 py-1.5">
          <StreamingMarkdown
            text={note.markdown}
            live={false}
            withMermaid={false}
            className="markdown text-base"
          />
        </div>
      )}
    </details>
  );
}
