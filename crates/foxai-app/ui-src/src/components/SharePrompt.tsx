import { Folder } from "lucide-react";
import { useEffect } from "react";

import {
  shareAccept,
  shareDismiss,
  sharePickAnother,
  useOverlay,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { Kbd } from "./ui/Kbd";

/**
 * The "share this folder" card, offered once per call when detection finds a
 * project folder. S (or Enter) shares it, P picks another folder with the
 * native picker, Escape declines for this call. Nothing is shared until the
 * user picks a button.
 */
export function SharePrompt(): React.ReactElement | null {
  const prompt = useOverlay((s) => s.overlay.sharePrompt);
  const call = useOverlay((s) => s.overlay.call);

  useEffect(() => {
    // A call/silence prompt owns the keys while it is up.
    if (!prompt || call) return;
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
      if (event.key === "Escape") {
        event.preventDefault();
        shareDismiss();
      } else if (event.key === "Enter" || event.key === "s" || event.key === "S") {
        event.preventDefault();
        shareAccept();
      } else if (["p", "P", "f", "F"].includes(event.key)) {
        event.preventDefault();
        sharePickAnother();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [prompt, call]);

  if (!prompt) return null;

  return (
    <div
      data-tone="info"
      role="region"
      aria-labelledby="share-prompt-text"
      className="card flex shrink-0 items-start gap-2 rounded-[12px] border border-info/32 surface-info p-4 text-sm"
    >
      <div className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm inner-surface-strong text-info">
        <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
      </div>
      <div className="min-w-0 flex-1">
        <p id="share-prompt-text" className="text-base font-medium text-foreground">
          Share “{prompt.name}” with FinalClues?
        </p>
        <p
          className="mt-1 truncate font-mono text-xs text-muted-foreground"
          data-tooltip={prompt.path}
        >
          {prompt.path}
        </p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="primary" onClick={shareAccept}>
            Share
            <Kbd aria-hidden="true">S</Kbd>
          </Button>
          <Button variant="secondary" onClick={sharePickAnother}>
            Pick another…
            <Kbd aria-hidden="true">P</Kbd>
          </Button>
          <Button variant="secondary" onClick={shareDismiss}>
            Not now
            <Kbd aria-hidden="true">Esc</Kbd>
          </Button>
        </div>
      </div>
    </div>
  );
}
