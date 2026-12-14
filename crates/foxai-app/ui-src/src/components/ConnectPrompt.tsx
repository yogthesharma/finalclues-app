import { FolderSearch } from "lucide-react";
import { useEffect } from "react";

import { projectConnect, projectDismiss, useOverlay } from "../state/overlay";
import { Button } from "./ui/Button";
import { Kbd } from "./ui/Kbd";

/**
 * The code coach's once-per-folder prompt (C14 §1): "Connect <name>?
 * Read-only." Connect uses the existing consent and `workspace.sync` path and
 * remembers the folder for the Series; Not now dismisses it for this meeting.
 * A folder is never connected without this click (or the Series memory).
 */
export function ConnectPrompt(): React.ReactElement | null {
  const prompt = useOverlay((s) => s.overlay.projectPrompt);
  const call = useOverlay((s) => s.overlay.call);
  const share = useOverlay((s) => s.overlay.sharePrompt);

  useEffect(() => {
    // A call prompt or the older share prompt owns the keys while it is up.
    if (!prompt || call || share) return;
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
        projectDismiss();
      } else if (event.key === "Enter" || event.key === "c" || event.key === "C") {
        event.preventDefault();
        projectConnect();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [prompt, call, share]);

  if (!prompt) return null;

  return (
    <div
      role="region"
      aria-labelledby="connect-prompt-text"
      className="card flex shrink-0 items-start gap-2 rounded-[12px] border border-info/32 bg-info/8 p-4 text-sm"
    >
      <div className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm bg-muted/65 text-info">
        <FolderSearch size={14} strokeWidth={1.75} aria-hidden="true" />
      </div>
      <div className="min-w-0 flex-1">
        <p id="connect-prompt-text" className="text-base font-medium text-foreground">
          Connect “{prompt.name}”? Read-only.
        </p>
        <p className="mt-1 truncate font-mono text-xs text-muted-foreground" data-tooltip={prompt.path}>
          {prompt.path}
        </p>
        <p className="mt-1 text-xs text-muted-foreground">
          FinalClues reads files and git state; it never writes or runs anything.
          {prompt.appName ? ` Found in ${prompt.appName}.` : ""}
        </p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="primary" onClick={projectConnect}>
            Connect
            <Kbd aria-hidden="true">C</Kbd>
          </Button>
          <Button variant="secondary" onClick={projectDismiss}>
            Not now
            <Kbd aria-hidden="true">Esc</Kbd>
          </Button>
        </div>
      </div>
    </div>
  );
}
