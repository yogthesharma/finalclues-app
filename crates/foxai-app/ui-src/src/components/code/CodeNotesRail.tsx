import { CircleCheck, ChevronRight } from "lucide-react";

import type { SplitCoachNotes } from "../../lib/codeTab";
import { NoteCallout } from "./NoteCallout";

/**
 * The bottom of the Code tab: a slim list for the notes that name no file,
 * plus the resolved ones folded under "Done". Notes that do name a file are
 * shown inline in the viewer instead.
 */
export function CodeNotesRail({
  split,
}: {
  split: SplitCoachNotes;
}): React.ReactElement | null {
  if (!split.general.length && !split.done.length) return null;
  return (
    <section
      aria-label="Coach notes"
      data-scroll
      data-no-drag
      className="code-notes max-h-[132px] shrink-0 overflow-y-auto rounded-[6px] border border-border p-1.5"
    >
      {split.general.length > 0 && (
        <div className="flex flex-col gap-1">
          {split.general.map((note) => (
            <NoteCallout key={note.id} note={note} showLocation />
          ))}
        </div>
      )}
      {split.done.length > 0 && (
        <details className="code-done group mt-1">
          <summary className="flex min-h-7 cursor-default list-none items-center gap-1 text-sm text-muted-foreground [&::-webkit-details-marker]:hidden">
            <ChevronRight
              size={12}
              strokeWidth={1.75}
              aria-hidden="true"
              className="transition-transform duration-150 ease-[cubic-bezier(.2,.8,.2,1)] group-open:rotate-90"
            />
            <CircleCheck size={12} strokeWidth={1.75} aria-hidden="true" />
            <span>Done ({split.done.length})</span>
          </summary>
          <div className="mt-1 flex flex-col gap-1">
            {split.done.map((note) => (
              <NoteCallout key={note.id} note={note} showLocation />
            ))}
          </div>
        </details>
      )}
    </section>
  );
}
