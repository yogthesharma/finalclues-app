import { TriangleAlert, X } from "lucide-react";
import { useEffect } from "react";

import { hideCameraError, useOverlay } from "../state/overlay";

/**
 * A short error toast for the camera button (C15 §2): a denied Screen
 * Recording permission or a capture that could not start. It dismisses itself
 * after five seconds and never replaces the permission card in the overlay.
 */
export function CameraToast(): React.ReactElement | null {
  const message = useOverlay((s) => s.cameraError);

  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => hideCameraError(), 5000);
    return () => window.clearTimeout(timer);
  }, [message]);

  if (!message) return null;

  return (
    <div
      role="alert"
      className="camera-toast inner-surface-strong flex shrink-0 items-start gap-2 rounded-[12px] border border-destructive/32 px-3 py-2"
    >
      <span className="mt-0.5 inline-flex shrink-0 text-destructive">
        <TriangleAlert size={14} strokeWidth={1.75} aria-hidden="true" />
      </span>
      <p className="m-0 flex-1 text-sm text-foreground">{message}</p>
      <button
        type="button"
        aria-label="Dismiss"
        data-tooltip="Dismiss"
        onClick={hideCameraError}
        className="inline-flex size-7 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
      >
        <X size={14} strokeWidth={1.75} aria-hidden="true" />
      </button>
    </div>
  );
}
