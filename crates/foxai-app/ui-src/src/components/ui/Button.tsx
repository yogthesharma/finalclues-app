import type { ButtonHTMLAttributes, ReactNode } from "react";

import { cn } from "../../lib/cn";

export type ButtonVariant =
  | "primary"
  | "secondary"
  | "ghost"
  | "danger"
  | "link"
  | "lime";
export type ButtonSize = "sm" | "md" | "lg";

const VARIANTS: Record<ButtonVariant, string> = {
  primary:
    "border-primary bg-primary text-primary-foreground hover:bg-primary/90",
  secondary:
    "border-input bg-transparent text-foreground hover:bg-muted hover:border-foreground/22",
  ghost: "border-transparent text-foreground hover:bg-muted",
  danger:
    "border-destructive/32 bg-transparent text-destructive-foreground hover:border-destructive/48 hover:bg-destructive/8",
  link: "border-transparent text-foreground underline-offset-4 hover:underline",
  lime: "border-transparent bg-brand-lime text-brand-lime-ink hover:bg-brand-lime",
};

const SIZES: Record<ButtonSize, string> = {
  sm: "h-7 gap-1 px-2.5 text-xs",
  md: "h-8 gap-1 px-3 text-sm",
  lg: "h-9 gap-1.5 px-4 text-sm",
};

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  children?: ReactNode;
}

/**
 * The pill button: fully rounded, a 1px lift on hover, a press on click and a
 * clear focus ring. Ported from the website's `Button` (the overlay keeps the
 * smaller control heights).
 */
export function Button({
  variant = "primary",
  size = "md",
  className,
  type = "button",
  children,
  ...props
}: ButtonProps): React.ReactElement {
  return (
    <button
      type={type}
      className={cn(
        "relative inline-flex shrink-0 cursor-pointer items-center justify-center gap-1 whitespace-nowrap rounded-full border font-medium outline-none transition-[transform,background-color,border-color,color] duration-150 ease-out hover:-translate-y-px active:translate-y-0 active:scale-[0.98] focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-64 disabled:hover:translate-y-0",
        VARIANTS[variant],
        SIZES[size],
        className,
      )}
      {...props}
    >
      {children}
    </button>
  );
}
