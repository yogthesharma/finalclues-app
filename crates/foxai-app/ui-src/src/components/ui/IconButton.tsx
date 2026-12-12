import type { ButtonHTMLAttributes, ReactNode } from "react";

import { cn } from "../../lib/cn";

export interface IconButtonProps
  extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "aria-label"> {
  /** Accessible label; also the tooltip text. */
  label: string;
  /** Tooltip text when it differs from the label. */
  tooltip?: string;
  size?: "sm" | "md";
  children: ReactNode;
}

/**
 * A square, control-height icon button. `data-tooltip` drives the CSS-only
 * tooltip, exactly like the old `.icon-button`.
 */
export function IconButton({
  label,
  tooltip,
  size = "md",
  className,
  type = "button",
  children,
  ...props
}: IconButtonProps): React.ReactElement {
  return (
    <button
      type={type}
      aria-label={label}
      data-tooltip={tooltip ?? label}
      className={cn(
        "inline-flex shrink-0 cursor-pointer items-center justify-center rounded-full border border-transparent text-muted-foreground outline-none transition-[background-color,border-color,color,transform] duration-150 ease-out hover:border-border hover:bg-muted hover:text-foreground active:scale-[0.98] active:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-64",
        size === "md" ? "size-7" : "size-6",
        className,
      )}
      {...props}
    >
      {children}
    </button>
  );
}
