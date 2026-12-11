import type { ReactNode } from "react";

/** Hide content visually but keep it for screen readers. */
export function VisuallyHidden({ children }: { children: ReactNode }): React.ReactElement {
  return (
    <span className="absolute h-px w-px overflow-hidden [clip-path:inset(50%)] whitespace-nowrap">
      {children}
    </span>
  );
}
