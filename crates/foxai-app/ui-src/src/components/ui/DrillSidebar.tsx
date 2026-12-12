import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  ChevronLeft,
  ChevronRight,
  PanelLeftClose,
  PanelLeftOpen,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";

import { cn } from "../../lib/cn";
import { VisuallyHidden } from "../VisuallyHidden";

/** One selectable row inside a panel. */
export interface DrillItem {
  id: string;
  label: string;
  icon?: ReactNode;
  onSelect: () => void;
  active?: boolean;
  /** Opens a sub-panel; shows a chevron and is announced as a drill target. */
  drillable?: boolean;
  /** A short trailing hint (a count, a status dot...). */
  trailing?: ReactNode;
}

/** One step of the drill-in stack. */
export interface DrillPanel {
  id: string;
  /** The panel title: shown under the back control and announced live. */
  title: string;
  /** The panel this one was opened from, for the back control ("‹ Settings"). */
  parentLabel?: string;
  items: DrillItem[];
  /** Content above the items (for example the root's Quick meeting CTA). */
  header?: ReactNode;
  /** Content below the items. */
  body?: ReactNode;
}

export interface DrillSidebarProps {
  /** Root panel first, the currently shown panel last. */
  panels: DrillPanel[];
  /** Header brand on the root panel: a mark and its wordmark. */
  brand: { label: string; mark: ReactNode };
  footer?: ReactNode;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  /** Pop one panel (Escape / Alt+Left, or the back control). */
  onBack: () => void;
  ariaLabel?: string;
  className?: string;
}

/** A no-overshoot spring, per the design rules. */
const SPRING = {
  type: "spring",
  stiffness: 520,
  damping: 46,
  mass: 0.9,
} as const;

const VARIANTS = {
  enter: (direction: number) => ({ x: direction * 24, opacity: 0 }),
  center: { x: 0, opacity: 1 },
  exit: (direction: number) => ({ x: direction * -24, opacity: 0 }),
};

/**
 * The signed-in sidebar.
 *
 * It is a stack of panels, not a second nested sidebar: opening a panel that
 * has sub-navigation slides the current list out to the left while the sub-list
 * slides in from the right (and the reverse on the way back). The header swaps
 * the brand for a compact back control labelled with the parent panel. Escape
 * and Alt+Left go back, focus follows the new panel, and the title is
 * announced to screen readers.
 */
export function DrillSidebar({
  panels,
  brand,
  footer,
  collapsed,
  onToggleCollapsed,
  onBack,
  ariaLabel = "Navigation",
  className,
}: DrillSidebarProps): React.ReactElement {
  const reduced = useReducedMotion();
  const current = panels[panels.length - 1];
  const depth = panels.length;

  // The motion direction follows the stack depth: deeper pushes to the right,
  // coming back reverses. Adjusting it during render keeps it right for the
  // same commit that changes the panel, and is safe under StrictMode.
  const [nav, setNav] = useState(() => ({ depth, direction: 1 }));
  if (nav.depth !== depth) {
    setNav({ depth, direction: depth > nav.depth ? 1 : -1 });
  }
  const direction = nav.direction;

  const bodyRef = useRef<HTMLDivElement>(null);
  const firstPanel = useRef(true);

  // Focus the first item whenever the panel changes (not on the first paint).
  useEffect(() => {
    if (firstPanel.current) {
      firstPanel.current = false;
      return;
    }
    bodyRef.current
      ?.querySelector<HTMLElement>("button:not([disabled]), a[href]")
      ?.focus();
  }, [current.id]);

  const transition = reduced
    ? { duration: 0 }
    : { x: SPRING, opacity: { duration: 0.16, ease: "easeOut" } as const };

  const onKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    const back =
      event.key === "Escape" || (event.altKey && event.key === "ArrowLeft");
    if (!back || depth <= 1) return;
    event.preventDefault();
    event.stopPropagation();
    onBack();
  };

  const drilled = depth > 1;

  return (
    <nav
      aria-label={ariaLabel}
      onKeyDown={onKeyDown}
      className={cn(
        "drill-sidebar flex min-h-0 shrink-0 flex-col gap-2 rounded-[14px] border border-border bg-card/60 p-2 transition-[width] duration-200 ease-out",
        collapsed ? "w-14" : "w-[232px]",
        className,
      )}
    >
      <div className="drill-header flex h-7 items-center gap-1.5" data-drag-handle="">
        {collapsed ? (
          drilled ? (
            <button
              type="button"
              onClick={onBack}
              aria-label={`Back to ${current.parentLabel || "the previous list"}`}
              data-tooltip={current.parentLabel || "Back"}
              className="mx-auto inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-muted-foreground outline-none transition-colors duration-150 hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <ChevronLeft size={16} strokeWidth={1.75} aria-hidden="true" />
            </button>
          ) : (
            <button
              type="button"
              onClick={onToggleCollapsed}
              aria-label="Expand the sidebar"
              aria-pressed
              data-tooltip="Expand"
              className="mx-auto inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-muted-foreground outline-none transition-colors duration-150 hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <PanelLeftOpen size={15} strokeWidth={1.75} aria-hidden="true" />
            </button>
          )
        ) : (
          <>
            {drilled ? (
              <button
                type="button"
                onClick={onBack}
                aria-label={`Back to ${current.parentLabel || "the previous list"}`}
                className="inline-flex h-7 min-w-0 cursor-pointer items-center gap-1 rounded-full border border-transparent px-2 text-sm font-medium text-muted-foreground outline-none transition-colors duration-150 hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
              >
                <ChevronLeft size={16} strokeWidth={1.75} aria-hidden="true" />
                <span className="truncate">{current.parentLabel || "Back"}</span>
              </button>
            ) : (
              <div className="flex min-w-0 flex-1 items-center gap-2 pl-1">
                <span className="inline-flex size-[18px] shrink-0 items-center justify-center text-primary">
                  {brand.mark}
                </span>
                <span className="truncate text-sm font-semibold select-none">
                  {brand.label}
                </span>
              </div>
            )}

            <button
              type="button"
              onClick={onToggleCollapsed}
              aria-label="Collapse the sidebar"
              aria-pressed={false}
              data-tooltip="Collapse"
              className="ml-auto inline-flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground outline-none transition-colors duration-150 hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <PanelLeftClose size={15} strokeWidth={1.75} aria-hidden="true" />
            </button>
          </>
        )}
      </div>

      {drilled && !collapsed && (
        <p className="drill-title truncate px-2 text-sm font-medium text-foreground">
          {current.title}
        </p>
      )}

      <div ref={bodyRef} className="drill-body relative min-h-0 flex-1 overflow-y-auto">
        <AnimatePresence mode="popLayout" custom={direction} initial={false}>
          <motion.div
            key={current.id}
            custom={direction}
            variants={VARIANTS}
            initial="enter"
            animate="center"
            exit="exit"
            transition={transition}
            className="flex flex-col gap-0.5"
          >
            {current.header}
            {current.items.map((item) => (
              <button
                key={item.id}
                type="button"
                aria-current={item.active ? "true" : undefined}
                data-tooltip={collapsed ? item.label : ""}
                title={collapsed ? item.label : undefined}
                onClick={item.onSelect}
                className={cn(
                  "drill-item group flex cursor-pointer items-center rounded-full text-left text-sm font-medium outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring",
                  collapsed ? "h-9 justify-center px-0" : "h-9 gap-2.5 px-3",
                  item.active
                    ? "bg-brand-lime text-brand-lime-ink hover:bg-brand-lime"
                    : "text-muted-foreground hover:bg-accent hover:text-foreground",
                )}
              >
                <span className="flex size-[18px] shrink-0 items-center justify-center">
                  {item.icon ??
                    (collapsed ? (
                      <span className="text-xs font-semibold uppercase">
                        {item.label.slice(0, 1)}
                      </span>
                    ) : null)}
                </span>
                {!collapsed && (
                  <>
                    <span className="min-w-0 flex-1 truncate">{item.label}</span>
                    {item.trailing}
                    {item.drillable && (
                      <ChevronRight
                        size={14}
                        strokeWidth={1.75}
                        aria-hidden="true"
                        className="shrink-0 opacity-60"
                      />
                    )}
                  </>
                )}
              </button>
            ))}
            {current.body}
          </motion.div>
        </AnimatePresence>
      </div>

      <div aria-live="polite" role="status">
        <VisuallyHidden>{`${current.title} navigation`}</VisuallyHidden>
      </div>

      {footer}
    </nav>
  );
}
