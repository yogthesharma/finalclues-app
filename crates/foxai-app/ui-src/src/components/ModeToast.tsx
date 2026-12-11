import { PencilLine, X } from "lucide-react";
import { useEffect } from "react";

import { hideModeToast, meetingMode, switchMode, useOverlay } from "../state/overlay";
import { Button } from "./ui/Button";

/**
 * A non-error hint when a Notes-mode session is asked to answer. Auto-hides
 * after eight seconds; the switch button appears only while Notes is active.
 */
export function ModeToast(): React.ReactElement | null {
  const message = useOverlay((s) => s.modeToast);
  const alreadyAssist = useOverlay((s) => meetingMode(s) === "assist");

  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => hideModeToast(), 8000);
    return () => window.clearTimeout(timer);
  }, [message]);

  if (!message) return null;

  return (
    <div className="mode-toast flex shrink-0 items-center gap-2 rounded-[12px] border border-info/32 bg-info/8 px-3 py-2">
      <span className="inline-flex shrink-0 text-info">
        <PencilLine size={14} strokeWidth={1.75} aria-hidden="true" />
      </span>
      <p className="flex-1 text-sm text-foreground">{message}</p>
      {!alreadyAssist && (
        <Button variant="secondary" onClick={() => switchMode("assist")}>
          Switch to Assist
        </Button>
      )}
      <button
        type="button"
        aria-label="Dismiss"
        data-tooltip="Dismiss"
        onClick={hideModeToast}
        className="inline-flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
      >
        <X size={14} strokeWidth={1.75} aria-hidden="true" />
      </button>
    </div>
  );
}
