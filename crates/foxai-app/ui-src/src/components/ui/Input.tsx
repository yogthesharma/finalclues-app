import type { ComponentPropsWithRef } from "react";

import { cn } from "../../lib/cn";

export type InputProps = ComponentPropsWithRef<"input">;

/** A text field styled to match the settings fields. */
export function Input({ className, ref, ...props }: InputProps): React.ReactElement {
  return (
    <input
      ref={ref}
      spellCheck={false}
      autoComplete="off"
      className={cn(
        "field-input h-8 min-w-0 flex-1 rounded-[10px] border border-input bg-muted px-3 text-sm text-foreground outline-none transition-colors duration-150 placeholder:text-muted-foreground/72 hover:border-ring/45 disabled:cursor-not-allowed disabled:opacity-64",
        className,
      )}
      {...props}
    />
  );
}
