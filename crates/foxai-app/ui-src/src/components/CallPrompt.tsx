import { Mic } from "lucide-react";
import { useEffect } from "react";

import { invoke } from "../lib/bridge";
import { endMeeting, useOverlay } from "../state/overlay";
import { Button } from "./ui/Button";
import { Kbd } from "./ui/Kbd";

/** Keep a silent meeting going: restart the silence clock in the app. */
function silenceKeepGoing(): void {
  void invoke("meeting_keep_going").catch(() => {});
}

/**
 * The silence prompt: a live meeting that has gone quiet offers to end itself.
 * It never acts until the user picks a button. E / K / Escape work while it is
 * up; fields keep their own keys.
 *
 * The offer to start listening (a detected call, or the listen shortcut with no
 * active meeting) belongs to the home route's `StartCard` now, so this only
 * renders the `silence` prompt.
 */
export function CallPrompt(): React.ReactElement | null {
  const call = useOverlay((s) => s.overlay.call);

  useEffect(() => {
    if (call?.source !== "silence") return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.isContentEditable ||
          (typeof target.closest === "function" &&
            target.closest("input, textarea, select, [contenteditable]")))
      ) {
        return;
      }
      if (event.key === "Escape" || event.key === "k" || event.key === "K") {
        event.preventDefault();
        silenceKeepGoing();
      } else if (event.key === "Enter" || event.key === "e" || event.key === "E") {
        event.preventDefault();
        void endMeeting();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [call]);

  if (call?.source !== "silence") return null;

  const minutes = call.silenceMinutes ?? 0;
  return (
    <div
      data-tone="info"
      role="region"
      aria-labelledby="silence-prompt-text"
      className="card flex shrink-0 items-start gap-2 rounded-[12px] border border-info/32 surface-info p-4 text-sm"
    >
      <div className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm inner-surface-strong text-info">
        <Mic size={14} strokeWidth={1.75} aria-hidden="true" />
      </div>
      <div className="min-w-0 flex-1">
        <p id="silence-prompt-text" className="text-base font-medium text-foreground">
          No one has spoken for {minutes} minutes
        </p>
        <p className="mt-1 text-sm text-muted-foreground">End this meeting?</p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="primary" onClick={() => void endMeeting()}>
            End meeting
            <Kbd aria-hidden="true">E</Kbd>
          </Button>
          <Button variant="secondary" onClick={silenceKeepGoing}>
            Keep going
            <Kbd aria-hidden="true">K</Kbd>
          </Button>
        </div>
      </div>
    </div>
  );
}
