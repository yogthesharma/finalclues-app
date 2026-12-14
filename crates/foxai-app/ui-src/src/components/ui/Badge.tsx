import type { HTMLAttributes, ReactNode } from "react";

import { cn } from "../../lib/cn";

export type BadgeVariant =
  | "default"
  | "secondary"
  | "outline"
  | "info"
  | "success"
  | "warning"
  | "error";

const VARIANTS: Record<BadgeVariant, string> = {
  default: "bg-primary text-primary-foreground",
  secondary: "bg-secondary text-secondary-foreground",
  outline: "border-input bg-transparent text-foreground",
  info: "border-info/32 surface-info text-info-foreground",
  success: "border-success/32 surface-success text-success-foreground",
  warning: "border-warning/32 surface-warning text-warning-foreground",
  error: "border-destructive/32 surface-destructive text-destructive-foreground",
};

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  variant?: BadgeVariant;
  /** A live dot before the label (the brand lime chip). */
  live?: boolean;
  children?: ReactNode;
}

/** A small pill label, ported from the website's `Badge`. */
export function Badge({
  variant = "outline",
  live = false,
  className,
  children,
  ...props
}: BadgeProps): React.ReactElement {
  return (
    <span
      className={cn(
        "relative inline-flex h-5.5 min-w-5.5 shrink-0 items-center justify-center gap-1 whitespace-nowrap rounded-full border border-transparent px-2 font-medium text-xs outline-none [&_svg]:pointer-events-none [&_svg]:shrink-0",
        live && "before:size-1.5 before:rounded-full before:bg-current before:content-['']",
        VARIANTS[variant],
        className,
      )}
      {...props}
    >
      {children}
    </span>
  );
}
