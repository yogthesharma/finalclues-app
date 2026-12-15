/**
 * The maths behind the overlay's fluid resize, kept free of React and the DOM
 * so it can be unit tested directly.
 *
 * The native window is transparent and frameless, and it is only as big as the
 * panel it shows. So the window must never be smaller than the panel: growing
 * it first is invisible (the extra space is transparent), while a window that
 * is one frame too small clips the panel mid-animation. The rule is therefore:
 *
 * - grow the window to the target on every axis the target gets bigger on,
 *   *before* the panel animates;
 * - animate the panel to the target;
 * - shrink the window to the target on every axis it got smaller on, *after*
 *   the animation finished.
 */

/** A box in CSS pixels. */
export interface Size {
  width: number;
  height: number;
}

/** How a change from `current` to `target` is sequenced. */
export interface ResizePlan {
  /** The window size to apply before the panel animates (never smaller). */
  grow: Size;
  /** The size the panel animates to, and the window shrinks to afterwards. */
  target: Size;
  /** True when the panel actually changes size. */
  changed: boolean;
}

/**
 * Plan one resize step.
 *
 * `current` is the window (and panel) size now, `target` is the size the panel
 * should settle at. The returned `grow` is the per-axis maximum, i.e. what the
 * window must be before the animation starts; `target` is both the animation's
 * end state and the size the window shrinks to when the animation completes.
 */
export function resizePlan(current: Size, target: Size): ResizePlan {
  return {
    grow: {
      width: Math.max(current.width, target.width),
      height: Math.max(current.height, target.height),
    },
    target,
    changed: current.width !== target.width || current.height !== target.height,
  };
}

/** The crossfade shared by every swapped piece of overlay content. */
export function crossfade(reduced: boolean): {
  initial: { opacity: number; filter: string };
  animate: { opacity: number; filter: string };
  exit: { opacity: number; filter: string };
  transition: { duration: number; ease: "easeOut" };
} {
  return {
    initial: { opacity: 0, filter: "blur(3px)" },
    animate: { opacity: 1, filter: "blur(0px)" },
    exit: { opacity: 0, filter: "blur(3px)" },
    transition: { duration: reduced ? 0 : 0.16, ease: "easeOut" },
  };
}

/** The duration the panel's own size animation takes, in seconds. */
export const RESIZE_SECONDS = 0.22;
