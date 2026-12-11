import { cn } from "../../lib/cn";

export interface SegmentedControlProps {
  options: string[];
  value: number;
  onSelect: (index: number) => void;
  ariaLabel?: string;
  className?: string;
}

/** The answer's sections as a segmented control (the old `.sections`). */
export function SegmentedControl({
  options,
  value,
  onSelect,
  ariaLabel,
  className,
}: SegmentedControlProps): React.ReactElement {
  return (
    <div
      role="group"
      aria-label={ariaLabel}
      className={cn(
        "flex max-w-full self-start overflow-x-auto rounded-full border border-border bg-muted p-0.5",
        className,
      )}
    >
      {options.map((option, index) => (
        <button
          key={`${option}-${index}`}
          type="button"
          aria-pressed={index === value}
          onClick={() => onSelect(index)}
          className={cn(
            "h-6 cursor-pointer rounded-full border-0 bg-transparent px-2 text-sm font-medium whitespace-nowrap outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring",
            index === value
              ? "bg-background text-foreground shadow-xs"
              : "text-muted-foreground hover:text-foreground",
          )}
        >
          {option}
        </button>
      ))}
    </div>
  );
}
