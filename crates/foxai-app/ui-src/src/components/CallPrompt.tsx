import { Mic } from "lucide-react";
import { useEffect } from "react";

import {
  continueCall,
  dismissCallPrompt,
  newCallMeeting,
  pickCallFolder,
  useOverlay,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { Kbd } from "./ui/Kbd";

/**
 * A call prompt, offered on any route. For a detected call it is titled after
 * the app; for a manual listen request (the shortcut with no active meeting) it
 * is titled "Start listening". Either way it never starts listening until the
 * user picks an action. N / C / F / Escape work while it is up; fields keep
 * their own keys.
 */
export function CallPrompt(): React.ReactElement | null {
  const call = useOverlay((s) => s.overlay.call);

  useEffect(() => {
    if (!call) return;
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
      const suggested = call.suggestedFolder;
      if (event.key === "Escape") {
        event.preventDefault();
        dismissCallPrompt();
      } else if (event.key === "n" || event.key === "N") {
        event.preventDefault();
        newCallMeeting();
      } else if ((event.key === "c" || event.key === "C") && suggested?.id) {
        event.preventDefault();
        continueCall(suggested.id);
      } else if (event.key === "f" || event.key === "F") {
        event.preventDefault();
        pickCallFolder();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [call]);

  if (!call) return null;

  const manual = call.source === "manual";
  const title = manual
    ? "Start listening"
    : `${String(call.title || `${call.app || "A call"} call`)} detected`;
  const suggested = call.suggestedFolder;

  return (
    <div
      data-tone="info"
      role="region"
      aria-labelledby="call-prompt-text"
      className="card flex shrink-0 items-start gap-2 rounded-[12px] border border-info/32 bg-info/8 p-4 text-sm"
    >
      <div className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm bg-muted/65 text-info">
        <Mic size={14} strokeWidth={1.75} aria-hidden="true" />
      </div>
      <div className="min-w-0 flex-1">
        <p id="call-prompt-text" className="text-base font-medium text-foreground">
          {title}
        </p>
        {!manual && (
          <p className="mt-1 text-sm text-muted-foreground">
            FinalClues never starts listening on its own.
          </p>
        )}
        <div className="mt-2 flex flex-wrap items-center gap-2">
          {suggested?.id && (
            <Button variant="primary" onClick={() => continueCall(suggested.id)}>
              Continue “{suggested.name || "folder"}”
              <Kbd aria-hidden="true">C</Kbd>
            </Button>
          )}
          <Button
            variant={suggested?.id ? "secondary" : "primary"}
            onClick={newCallMeeting}
          >
            New meeting
            <Kbd aria-hidden="true">N</Kbd>
          </Button>
          <Button variant="secondary" onClick={pickCallFolder}>
            Pick folder…
            <Kbd aria-hidden="true">F</Kbd>
          </Button>
          <Button variant="secondary" onClick={dismissCallPrompt}>
            Dismiss
            <Kbd aria-hidden="true">Esc</Kbd>
          </Button>
        </div>
      </div>
    </div>
  );
}
