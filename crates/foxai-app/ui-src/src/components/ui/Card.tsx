import type { HTMLAttributes, ReactNode } from "react";

import { cn } from "../../lib/cn";

export interface CardProps extends HTMLAttributes<HTMLDivElement> {
  children?: ReactNode;
}

/** A hairline card on the `card` surface, ported from the website's `Card`. */
export function Card({ className, children, ...props }: CardProps): React.ReactElement {
  return (
    <div
      className={cn(
        "relative flex flex-col rounded-[20px] border border-border bg-card text-card-foreground transition-shadow duration-150 ease-out hover:shadow-sm",
        className,
      )}
      {...props}
    >
      {children}
    </div>
  );
}
