import { useEffect, useId, useRef, useState, type ReactNode } from "react";

import { cn } from "../../lib/cn";

export interface MenuItemSpec {
  label: string;
  icon?: ReactNode;
  onSelect: () => void;
  disabled?: boolean;
  /** A key hint shown at the end of the row. */
  hint?: string;
  destructive?: boolean;
}

export interface MenuProps {
  /** The trigger content (usually an icon or a label). */
  trigger: ReactNode;
  /** Accessible label for the trigger. */
  label: string;
  items: MenuItemSpec[];
  align?: "start" | "end";
  side?: "top" | "bottom";
  className?: string;
  triggerClassName?: string;
  /** Extra classes for the popup surface (the Earlier menu fades it). */
  popupClassName?: string;
  /** Tooltip text for the trigger. */
  tooltip?: string;
}

/**
 * A small dropdown menu: a trigger button and a popup of items. Closes on
 * Escape, on an outside click and after a selection.
 */
export function Menu({
  trigger,
  label,
  items,
  align = "start",
  side = "bottom",
  className,
  triggerClassName,
  popupClassName,
  tooltip,
}: MenuProps): React.ReactElement {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const id = useId();

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  return (
    <div ref={rootRef} className={cn("relative", className)}>
      <button
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        data-tooltip={tooltip ?? label}
        onClick={() => setOpen((value) => !value)}
        className={cn(
          "inline-flex shrink-0 items-center justify-center gap-1 rounded-full border border-input text-muted-foreground outline-none transition-[background-color,border-color,color] duration-150 ease-out hover:border-border hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background",
          triggerClassName,
        )}
      >
        {trigger}
      </button>
      {open && (
        <div
          id={id}
          role="menu"
          className={cn(
            "absolute z-40 min-w-44 rounded-lg border border-border p-1 text-popover-foreground shadow-lg",
            popupClassName ? popupClassName : "bg-popover",
            side === "bottom" ? "top-[calc(100%+6px)]" : "bottom-[calc(100%+6px)]",
            align === "start" ? "left-0" : "right-0",
          )}
        >
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              disabled={item.disabled}
              onClick={() => {
                setOpen(false);
                item.onSelect();
              }}
              className={cn(
                "flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm outline-none hover:bg-accent focus-visible:bg-accent disabled:pointer-events-none disabled:opacity-64",
                item.destructive && "text-destructive-foreground",
              )}
            >
              {item.icon}
              <span className="flex-1 truncate">{item.label}</span>
              {item.hint && (
                <span className="text-xs text-muted-foreground tabular-nums">
                  {item.hint}
                </span>
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
