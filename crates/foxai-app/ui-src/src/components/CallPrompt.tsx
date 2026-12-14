import { Mic } from "lucide-react";
import { useEffect } from "react";

import { invoke } from "../lib/bridge";
import {
  continueCall,
  dismissCallPrompt,
  endMeeting,
  newCallMeeting,
  pickCallFolder,
  useOverlay,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { Kbd } from "./ui/Kbd";

/** Keep a silent meeting going: restart the silence clock in the app. */
function silenceKeepGoing(): void {
  void invoke("meeting_keep_going").catch(() => {});
}

/**
 * A prompt card, offered on any route. For a detected call it is titled after
 * the app; for a manual listen request (the shortcut with no active meeting) it
 * is titled "Start listening"; for a silent meeting it offers to end the
 * meeting. It never acts until the user picks a button. N / C / F / Escape work
 * while a call prompt is up, E / K / Escape while a silence prompt is up;
 * fields keep their own keys.
 */
export function CallPrompt(): React.ReactElement | null {
  const call = useOverlay((s) => s.overlay.call);

  useEffect(() => {
    if (!call) return;
    const silence = call.source === "silence";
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
      if (silence) {
        if (event.key === "Escape" || event.key === "k" || event.key === "K") {
          event.preventDefault();
          silenceKeepGoing();
        } else if (event.key === "Enter" || event.key === "e" || event.key === "E") {
          event.preventDefault();
          void endMeeting();
        }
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
      } else if (["s", "S", "f", "F"].includes(event.key)) {
        event.preventDefault();
        pickCallFolder();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [call]);

  if (!call) return null;

  const silence = call.source === "silence";
  if (silence) {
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
      className="card flex shrink-0 items-start gap-2 rounded-[12px] border border-info/32 surface-info p-4 text-sm"
    >
      <div className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm inner-surface-strong text-info">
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
              Continue “{suggested.name || "series"}”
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
            Pick series…
            <Kbd aria-hidden="true">S</Kbd>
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
