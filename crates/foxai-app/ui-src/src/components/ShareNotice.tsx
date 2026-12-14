import { Folder, X } from "lucide-react";
import { useEffect, useState } from "react";

import { shareStop, useOverlay } from "../state/overlay";
import { Button } from "./ui/Button";

/**
 * A non-blocking notice shown when a folder is shared automatically from a
 * Series. It carries a Stop sharing action (which also forgets the Series
 * folder) and auto-hides after a few seconds.
 */
export function ShareNotice(): React.ReactElement | null {
  const notice = useOverlay((s) => s.overlay.shareNotice);
  const [hidden, setHidden] = useState(false);
  const key = notice ? `${notice.source}:${notice.name}` : "";

  useEffect(() => {
    setHidden(false);
    if (!key) return;
    const timer = window.setTimeout(() => setHidden(true), 6000);
    return () => window.clearTimeout(timer);
  }, [key]);

  if (!notice || hidden) return null;

  return (
    <div
      data-tone="info"
      role="status"
      className="card flex shrink-0 items-center gap-2 rounded-[12px] border border-info/32 surface-info px-3 py-2"
    >
      <span className="inline-flex shrink-0 text-info">
        <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
      </span>
      <p className="min-w-0 flex-1 truncate text-sm text-foreground">
        Sharing <span className="font-medium">{notice.name}</span> (from this Series)
      </p>
      <Button variant="secondary" size="sm" onClick={shareStop}>
        Stop sharing
      </Button>
      <button
        type="button"
        aria-label="Dismiss"
        data-tooltip="Dismiss"
        onClick={() => setHidden(true)}
        className="inline-flex size-7 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
      >
        <X size={14} strokeWidth={1.75} aria-hidden="true" />
      </button>
    </div>
  );
}
