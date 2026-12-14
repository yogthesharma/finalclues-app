import { motion, useReducedMotion } from "motion/react";
import { useEffect, useRef } from "react";

import { cn } from "./lib/cn";
import { loadThemeFromConfig } from "./lib/theme";
import { AppShell } from "./components/AppShell";
import { BrandMark } from "./components/BrandMark";
import { CallPrompt } from "./components/CallPrompt";
import { CameraToast } from "./components/CameraToast";
import { Cards } from "./components/Cards";
import { ConnectPrompt } from "./components/ConnectPrompt";
import { MeetingRoute } from "./components/MeetingRoute";
import { ModeToast } from "./components/ModeToast";
import { ShareNotice } from "./components/ShareNotice";
import { SharePrompt } from "./components/SharePrompt";
import { SignedOutScreen } from "./components/SignedOutScreen";
import { StatusBar } from "./components/StatusBar";
import {
  bootOverlay,
  liveMeeting,
  overlayDrag,
  overlayFit,
  overlayRegions,
  overlayStore,
  useOverlay,
} from "./state/overlay";
import { projectStore } from "./state/project";
import { initSettings } from "./state/settings";

/**
 * True when a press landed on a scrollbar of `target` or one of its scrollable
 * ancestors. The press offset is measured from the element's padding box, so an
 * offset past `clientWidth`/`clientHeight` is on the scrollbar (or border).
 */
function pressingScrollbar(target: HTMLElement, event: MouseEvent): boolean {
  let element: HTMLElement | null = target;
  while (element) {
    const style = window.getComputedStyle(element);
    const scrollsY =
      element.scrollHeight > element.clientHeight + 1 &&
      /(auto|scroll|overlay)/.test(style.overflowY);
    const scrollsX =
      element.scrollWidth > element.clientWidth + 1 &&
      /(auto|scroll|overlay)/.test(style.overflowX);
    if (scrollsX || scrollsY) {
      const box = element.getBoundingClientRect();
      const offsetY = event.clientY - box.top - element.clientTop;
      const offsetX = event.clientX - box.left - element.clientLeft;
      if (scrollsY && offsetX >= element.clientWidth) return true;
      if (scrollsX && offsetY >= element.clientHeight) return true;
    }
    element = element.parentElement;
  }
  return false;
}

/**
 * The overlay window. The page asks the Rust side for the current state on load
 * (`overlay_state`) and then follows `overlay-state` events, so nothing emitted
 * while the page was still loading is lost.
 *
 * Three shapes, in order: a short splash until the first state arrives, the
 * sign-in screen while signed out, and the signed-in UI (the live meeting, or
 * the browsing shell).
 */
export function App(): React.ReactElement {
  const reduced = useReducedMotion();
  const route = useOverlay((s) => s.route);
  const active = useOverlay((s) => s.active);
  const stealth = useOverlay((s) => s.overlay.stealth);
  const opacity = useOverlay((s) => s.opacity);
  const live = useOverlay((s) => liveMeeting(s));
  const signedIn = useOverlay((s) => Boolean(s.overlay.signedIn));
  const connection = useOverlay((s) => s.overlay.connection);
  const booted = useOverlay((s) => s.booted);
  const panelRef = useRef<HTMLDivElement>(null);

  // Boot: wire the events and load the initial state + theme.
  useEffect(() => {
    initSettings();
    bootOverlay();
    void loadThemeFromConfig();
    document.documentElement.style.setProperty(
      "--max-height",
      `${Math.round(window.screen.availHeight * 0.92)}px`,
    );
  }, []);

  // Route classes keep the glass look on the live meeting only.
  useEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("route-home", route === "home");
    root.classList.toggle("route-meeting", route === "meeting");
    root.classList.toggle("route-settings", route === "settings");
    root.classList.toggle("is-live-meeting", live);
  }, [route, live]);

  // ui.opacity, applied to the panel's alpha chain.
  useEffect(() => {
    const percent = Math.max(10, Math.min(100, opacity * 100));
    document.documentElement.style.setProperty("--panel-alpha", `${percent}%`);
  }, [opacity]);

  // The native window follows the panel's height (see windows::fit_overlay).
  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
    let fitted = 0;
    const observer = new ResizeObserver(() => {
      const height = Math.ceil(panel.getBoundingClientRect().height);
      if (height === fitted) return;
      fitted = height;
      overlayFit(height);
    });
    observer.observe(panel);
    return () => observer.disconnect();
  }, []);

  // Only controls and the shell take the mouse; the rest clicks through.
  //
  // The regions are re-sent on a short interval and, crucially, immediately
  // (next animation frame) after any store change that can move or resize a
  // control: tab switches, board changes, panel clear/restore and notes. A
  // click-through window that only updated on a timer would swallow the first
  // click after such a change, so every region is padded by a few pixels too.
  useEffect(() => {
    const PAD = 6;
    let sent = "";
    let queued = false;
    const report = () => {
      queued = false;
      const regions = Array.from(
        document.querySelectorAll(
          ".statusbar, .shell-region, .board-scroll, .project-panel, .project-preview, [role='tree'], [role='button'], [role='tab'], [role='menuitem'], button, a[href], input, select, textarea",
        ),
      )
        .concat(
          Array.from(document.querySelectorAll(".tab-panel")).filter(
            (el) => el.scrollHeight > el.clientHeight + 1,
          ),
        )
        .map((el) => el.getBoundingClientRect())
        .filter((box) => box.width > 0 && box.height > 0)
        .map((box) => [
          Math.max(0, box.x - PAD),
          Math.max(0, box.y - PAD),
          box.width + PAD * 2,
          box.height + PAD * 2,
        ]);
      const next = JSON.stringify(regions);
      if (next === sent) return;
      sent = next;
      overlayRegions(regions);
    };
    const soon = () => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(report);
    };
    const timer = window.setInterval(report, 100);
    const unsubscribeOverlay = overlayStore.subscribe(soon);
    const unsubscribeProject = projectStore.subscribe(soon);
    soon();
    return () => {
      window.clearInterval(timer);
      unsubscribeOverlay();
      unsubscribeProject();
    };
  }, [route, signedIn, booted]);

  // Drag the window from anywhere that is not an interactive control. The drag
  // starts only once the pointer has moved, so a press that does not move stays
  // a click (a native drag would otherwise swallow it). `[data-drag-handle]`
  // keeps working because those areas are just non-interactive space too.
  useEffect(() => {
    const INTERACTIVE = [
      "button",
      "a",
      "input",
      "select",
      "textarea",
      "label",
      "[contenteditable]",
      "[role='button']",
      "[role='slider']",
      "[role='switch']",
      "[role='tab']",
      "[role='menuitem']",
      "[role='option']",
      "[role='radio']",
      "[role='checkbox']",
      "[role='scrollbar']",
      "[data-no-drag]",
    ].join(",");
    const DRAG_THRESHOLD = 3;
    let start: { x: number; y: number } | null = null;
    let dragging = false;

    const onMove = (event: MouseEvent) => {
      if (!start || dragging) return;
      const moved = Math.hypot(event.clientX - start.x, event.clientY - start.y);
      if (moved < DRAG_THRESHOLD) return;
      dragging = true;
      overlayDrag();
    };
    const end = () => {
      start = null;
      dragging = false;
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", end);
    };
    const onMouseDown = (event: MouseEvent) => {
      if (event.button !== 0) return;
      const target = event.target as HTMLElement | null;
      if (!target || target.closest(INTERACTIVE)) return;
      if (pressingScrollbar(target, event)) return;
      start = { x: event.clientX, y: event.clientY };
      dragging = false;
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", end);
    };
    document.addEventListener("mousedown", onMouseDown);
    return () => {
      document.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", end);
    };
  }, []);

  return (
    <div
      id="panel"
      ref={panelRef}
      role="region"
      aria-label="FinalClues"
      className={cn(
        "panel flex w-screen flex-col gap-2 overflow-hidden rounded-[16px] border border-border p-3 px-4 shadow-md",
        active && "is-active",
        stealth && live && "is-stealth",
      )}
      style={{ maxHeight: "var(--max-height, 720px)" }}
    >
      {!booted ? (
        <div className="flex min-h-[160px] flex-1 items-center justify-center text-primary">
          <BrandMark className="h-8 w-10" />
        </div>
      ) : !signedIn && connection !== "reconnecting" ? (
        <SignedOutScreen />
      ) : route === "meeting" ? (
        <>
          <StatusBar />
          <Cards />
          <ModeToast />
          <CameraToast />
          <ShareNotice />
          <CallPrompt />
          <SharePrompt />
          <ConnectPrompt />
          <MeetingRoute />
        </>
      ) : (
        <motion.div
          key="shell"
          initial={reduced ? false : { opacity: 0, y: 8 }}
          animate={{ opacity: 1, y: 0 }}
          transition={reduced ? { duration: 0 } : { duration: 0.2, ease: "easeOut" }}
          className="flex min-h-0 flex-col gap-2"
        >
          <Cards />
          <ModeToast />
          <ShareNotice />
          <CallPrompt />
          <SharePrompt />
          <ConnectPrompt />
          <AppShell />
        </motion.div>
      )}
    </div>
  );
}
