import type { SelectHTMLAttributes } from "react";

import { cn } from "../../lib/cn";

export interface SelectOption {
  value: string;
  label: string;
}

export interface SelectProps
  extends Omit<SelectHTMLAttributes<HTMLSelectElement>, "children"> {
  options: SelectOption[];
}

/** A native select styled to match the settings fields. */
export function Select({
  options,
  className,
  ...props
}: SelectProps): React.ReactElement {
  return (
    <select
      className={cn(
        "field-select h-8 min-w-0 flex-1 rounded-[10px] border border-input bg-muted px-3 text-sm text-foreground outline-none transition-colors duration-150 hover:border-ring/45 disabled:cursor-not-allowed disabled:opacity-64",
        className,
      )}
      {...props}
    >
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}
