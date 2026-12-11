import type { ReactNode } from "react";

import { cn } from "../../lib/cn";

export interface SidebarItem {
  id: string;
  label: string;
  icon: ReactNode;
}

export interface SidebarProps {
  items: SidebarItem[];
  active: string;
  onSelect: (id: string) => void;
  ariaLabel?: string;
  className?: string;
}

/**
 * The settings navigation: a full-height column of grouped rows with a lime
 * active pill, modelled on the website dashboard's `app-sidebar.tsx`.
 */
export function Sidebar({
  items,
  active,
  onSelect,
  ariaLabel = "Settings sections",
  className,
}: SidebarProps): React.ReactElement {
  return (
    <nav
      aria-label={ariaLabel}
      className={cn("flex shrink-0 flex-col gap-0.5", className)}
    >
      {items.map((item) => {
        const selected = item.id === active;
        return (
          <button
            key={item.id}
            type="button"
            aria-current={selected ? "true" : undefined}
            onClick={() => onSelect(item.id)}
            className={cn(
              "flex h-9 cursor-pointer items-center gap-2.5 rounded-full px-3 text-left text-sm font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring",
              selected
                ? "bg-brand-lime text-brand-lime-ink hover:bg-brand-lime"
                : "text-muted-foreground hover:bg-accent hover:text-foreground",
            )}
          >
            <span className="flex size-[18px] shrink-0 items-center justify-center">
              {item.icon}
            </span>
            <span className="truncate">{item.label}</span>
          </button>
        );
      })}
    </nav>
  );
}
