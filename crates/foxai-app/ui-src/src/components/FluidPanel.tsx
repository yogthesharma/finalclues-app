import { motion, useReducedMotion } from "motion/react";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { cn } from "../lib/cn";
import { RESIZE_SECONDS, resizePlan, type Size } from "../lib/fluid";
import {
  overlayGeometry,
  overlaySize,
  type OverlayGeometry,
} from "../state/overlay";

/** The panel's one hairline border; the animated height has to include it. */
const BORDER = 1;

/** The window's inner size in CSS pixels (the panel fills it). */
function windowBox(): Size {
  return { width: window.innerWidth, height: window.innerHeight };
}

/** Ask for a window size unless it already has it (the resize is async). */
function requestSize(size: Size): void {
  const win = windowBox();
  if (win.width === size.width && win.height === size.height) return;
  overlaySize(size.width, size.height);
}

export interface FluidPanelProps {
  /** True while the overlay is the compact home column. */
  compact: boolean;
  children: ReactNode;
  /** Extra panel classes (`is-active`, `is-stealth`). */
  className?: string;
  /** Called when the panel stopped moving, so the clickable regions refresh. */
  onSettled?: () => void;
}

/**
 * The one surface of the overlay: a panel that IS the window.
 *
 * Every change of state (collapsed ↔ expanded, buttons ↔ the Series picker, home
 * ↔ meeting) animates this panel's width and height, so it reads as one
 * component changing size instead of a card being swapped inside a frame.
 *
 * The native window is transparent and frameless, so it may be larger than the
 * panel but never smaller. `resizePlan` gives the order: on every axis the panel
 * grows on, the window grows first (the extra transparent space is invisible);
 * on every axis it shrinks on, the window only shrinks once the animation has
 * finished. The panel keeps its content at the target width from the first
 * frame, so text never re-wraps mid-animation, and any overflow stays clipped
 * until the window catches up.
 */
export function FluidPanel({
  compact,
  children,
  className,
  onSettled,
}: FluidPanelProps): React.ReactElement {
  const reduced = Boolean(useReducedMotion());
  const panelRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [geometry, setGeometry] = useState<OverlayGeometry | null>(null);
  const [contentHeight, setContentHeight] = useState(0);
  const [box, setBox] = useState<Size | null>(null);
  const boxRef = useRef<Size | null>(null);
  const targetRef = useRef<Size | null>(null);
  const settled = useRef(onSettled);
  settled.current = onSettled;

  // Both widths and the tallest window come from Rust's layout maths, so the
  // page never guesses them. Refetched when the display changes (a resize).
  useEffect(() => {
    let alive = true;
    const load = () => {
      void overlayGeometry().then((next) => {
        if (!alive || !next) return;
        setGeometry((prev) =>
          prev &&
          prev.compact === next.compact &&
          prev.wide === next.wide &&
          prev.maxHeight === next.maxHeight
            ? prev
            : next,
        );
      });
    };
    load();
    window.addEventListener("resize", load);
    return () => {
      alive = false;
      window.removeEventListener("resize", load);
    };
  }, []);

  const panelWidth = geometry
    ? compact
      ? geometry.compact
      : geometry.wide
    : window.innerWidth;
  const maxHeight = geometry?.maxHeight;

  // The content keeps its final width, so its natural height is measured for
  // the size the panel is heading to, never for the animated in-between one.
  useEffect(() => {
    const element = contentRef.current;
    if (!element) return;
    const measure = () => {
      const height = Math.ceil(element.getBoundingClientRect().height);
      setContentHeight((prev) => (prev === height ? prev : height));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [panelWidth]);

  useLayoutEffect(() => {
    if (contentHeight <= 0) return;
    const height = maxHeight
      ? Math.min(Math.round(contentHeight + BORDER * 2), Math.round(maxHeight))
      : Math.round(contentHeight + BORDER * 2);
    const target: Size = { width: Math.round(panelWidth), height };
    const plan = resizePlan(boxRef.current ?? windowBox(), target);
    targetRef.current = plan.target;
    boxRef.current = plan.target;
    setBox(plan.target);
    if (!plan.changed || reduced) {
      // Nothing to animate (or motion is off): go straight to the final size.
      requestSize(plan.target);
      return;
    }
    const win = windowBox();
    if (plan.grow.width > win.width || plan.grow.height > win.height) {
      // Grow the transparent window first; the panel animates inside it.
      requestSize(plan.grow);
    }
  }, [panelWidth, contentHeight, maxHeight, reduced]);

  // Shrink the window only once the panel has actually reached its target, so
  // the window never cuts the animation (or the panel) off.
  const onAnimationComplete = () => {
    const target = targetRef.current;
    const element = panelRef.current;
    if (!target || !element) return;
    const rect = element.getBoundingClientRect();
    if (
      Math.abs(rect.width - target.width) > 1 ||
      Math.abs(rect.height - target.height) > 1
    ) {
      return;
    }
    settled.current?.();
    requestSize(target);
  };

  const innerWidth = Math.max(1, Math.round(panelWidth) - BORDER * 2);

  return (
    <motion.div
      id="panel"
      ref={panelRef}
      role="region"
      aria-label="FinalClues"
      className={cn(
        "panel relative mx-auto shrink-0 overflow-hidden rounded-[16px] border border-border shadow-md",
        className,
      )}
      style={{ maxHeight: "var(--max-height, 720px)" }}
      initial={false}
      animate={
        box ? { width: box.width, height: box.height } : false
      }
      transition={
        reduced
          ? { duration: 0 }
          : { duration: RESIZE_SECONDS, ease: [0.2, 0.8, 0.2, 1] }
      }
      onAnimationComplete={onAnimationComplete}
    >
      <div
        ref={contentRef}
        className="relative left-1/2 flex -translate-x-1/2 flex-col gap-2 p-3 px-4"
        style={{ width: innerWidth }}
      >
        {children}
      </div>
    </motion.div>
  );
}
