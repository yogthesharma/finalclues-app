import { cn } from "../../lib/cn";

export interface SwitchProps {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  /** Accessible label for the switch. */
  label: string;
  id?: string;
  className?: string;
}

/**
 * A checkbox styled as the website's `Switch`, still keyboard accessible. The
 * hidden input carries the state; `group-has-checked:` paints the track and
 * thumb from the label, so the thumb can live inside the track.
 */
export function Switch({
  checked,
  onCheckedChange,
  disabled = false,
  label,
  id,
  className,
}: SwitchProps): React.ReactElement {
  return (
    <label
      className={cn(
        "group relative inline-flex cursor-pointer items-center [--thumb-size:16px]",
        disabled && "cursor-not-allowed opacity-64",
        className,
      )}
    >
      <input
        id={id}
        type="checkbox"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onCheckedChange(event.target.checked)}
        className="peer absolute size-px opacity-0"
      />
      <span
        className={cn(
          "relative inline-flex h-[calc(var(--thumb-size)+2px)] w-[calc(var(--thumb-size)*2-2px)] items-center rounded-full bg-foreground/16 p-px transition-colors duration-150",
          "group-has-checked:bg-brand-lime peer-focus-visible:ring-2 peer-focus-visible:ring-ring peer-focus-visible:ring-offset-1 peer-focus-visible:ring-offset-background",
        )}
      >
        <span
          className={cn(
            "absolute top-px left-px size-(--thumb-size) rounded-full bg-background shadow-sm transition-transform duration-150",
            "group-has-checked:translate-x-[calc(var(--thumb-size)-4px)] group-has-checked:bg-brand-lime-ink",
          )}
        />
      </span>
    </label>
  );
}
