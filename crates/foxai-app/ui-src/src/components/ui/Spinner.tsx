import { LoaderCircle } from "lucide-react";

import { cn } from "../../lib/cn";

/** A single rotating glyph, the website's `Spinner`. */
export function Spinner({
  className,
  size = 16,
}: {
  className?: string;
  size?: number;
}): React.ReactElement {
  return (
    <LoaderCircle
      aria-hidden="true"
      className={cn("animate-[spin_1s_linear_infinite]", className)}
      size={size}
    />
  );
}
