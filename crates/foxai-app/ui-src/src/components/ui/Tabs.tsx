import { useRef, type ReactNode } from "react";

import { cn } from "../../lib/cn";
import { prettyKeys } from "../../lib/pretty";
import { Kbd } from "./Kbd";

export interface TabItem {
  value: string;
  label: string;
  icon?: ReactNode;
  hidden?: boolean;
  /** A dot on a tab that has content but is not selected. */
  hasContent?: boolean;
}

export interface TabsProps {
  items: TabItem[];
  value: string;
  onChange: (value: string) => void;
  ariaLabel?: string;
  className?: string;
  /**
   * The accelerator that selects the next tab (`cycle_tabs`). When there are
   * two or more visible tabs it is shown right-aligned as a key-cap hint.
   */
  shortcut?: string;
}

/**
 * The website's underline `Tabs`: no track, a 2px primary indicator under the
 * active tab and a small dot on a tab that has content. Arrow keys move
 * between the visible tabs. With two or more tabs, the configured "next tab"
 * shortcut is shown on the right so the tab bar is discoverable.
 */
export function Tabs({
  items,
  value,
  onChange,
  ariaLabel,
  className,
  shortcut,
}: TabsProps): React.ReactElement {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const visible = items.filter((item) => !item.hidden);

  const move = (index: number, step: number) => {
    if (!visible.length) return;
    const next = (index + step + visible.length) % visible.length;
    const target = visible[next];
    onChange(target.value);
    const targetIndex = items.findIndex((item) => item.value === target.value);
    refs.current[targetIndex]?.focus();
  };

  return (
    // The hint sits outside the tablist: a `tablist` may only contain tabs.
    <div
      className={cn(
        "flex items-center border-b border-border text-muted-foreground",
        shortcut && visible.length >= 2 ? "w-full" : "self-start",
        className,
      )}
    >
      <div role="tablist" aria-label={ariaLabel} className="flex items-center gap-0.5">
        {items.map((item, index) => {
          if (item.hidden) return null;
          const selected = item.value === value;
          return (
            <button
              key={item.value}
              ref={(el) => {
                refs.current[index] = el;
              }}
              id={`tab-button-${item.value}`}
              type="button"
              role="tab"
              aria-selected={selected}
              tabIndex={selected ? 0 : -1}
              data-has-content={item.hasContent && !selected ? "true" : "false"}
              onClick={() => onChange(item.value)}
              onKeyDown={(event) => {
                if (event.key === "ArrowRight") {
                  event.preventDefault();
                  move(visible.indexOf(item), 1);
                } else if (event.key === "ArrowLeft") {
                  event.preventDefault();
                  move(visible.indexOf(item), -1);
                }
              }}
              className={cn(
                "relative inline-flex h-7 cursor-pointer items-center justify-center gap-1 rounded-[10px] border border-transparent px-3 text-sm font-medium outline-none transition-colors duration-150 hover:bg-accent/50 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
                selected && "text-foreground",
                selected &&
                  "after:absolute after:right-0 after:-bottom-px after:left-0 after:h-0.5 after:rounded-[2px] after:bg-primary after:content-['']",
                item.hasContent &&
                  !selected &&
                  "after:absolute after:top-1 after:right-1 after:size-1 after:rounded-full after:bg-primary after:content-['']",
              )}
            >
              {item.icon}
              {item.label}
            </button>
          );
        })}
      </div>
      {shortcut && visible.length >= 2 && (
        <span className="ml-auto flex shrink-0 items-center gap-1.5 pr-1 text-xs text-muted-foreground">
          <span className="hidden sm:inline">next tab</span>
          <Kbd>{prettyKeys(shortcut)}</Kbd>
        </span>
      )}
    </div>
  );
}
