import { BookOpen, Sparkles } from "lucide-react";

import { cn } from "../lib/cn";
import type { AnswerSource } from "../state/overlay";

/** Show at most this many meeting titles before folding the rest into "+N more". */
const MAX_SHOWN = 2;

/**
 * Where an answer came from: earlier meetings, or the model's general
 * knowledge. Always visible next to an answer so the overlay does not rely on a
 * hover tooltip during a live meeting.
 */
export function AnswerSourceLine({
  source,
  className,
}: {
  source: AnswerSource | null;
  className?: string;
}): React.ReactElement {
  if (!source || source.count <= 0) {
    return (
      <p
        data-source="general"
        className={cn(
          "flex items-center gap-1.5 text-xs text-muted-foreground",
          className,
        )}
      >
        <Sparkles size={12} strokeWidth={1.75} className="shrink-0" aria-hidden="true" />
        <span className="min-w-0">General answer</span>
      </p>
    );
  }

  const shown = source.meetings
    .slice(0, MAX_SHOWN)
    .map((meeting) =>
      meeting.date ? `${meeting.title} (${meeting.date})` : meeting.title,
    )
    .filter(Boolean);
  const extra = Math.max(0, source.count - shown.length);

  return (
    <p
      data-source="meetings"
      className={cn("flex items-start gap-1.5 text-xs text-muted-foreground", className)}
    >
      <BookOpen size={12} strokeWidth={1.75} className="mt-0.5 shrink-0" aria-hidden="true" />
      <span className="min-w-0">
        From your meetings
        {shown.length ? ` · ${shown.join(" · ")}` : ""}
        {extra > 0 ? ` +${extra} more` : ""}
      </span>
    </p>
  );
}
