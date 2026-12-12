import { motion, useReducedMotion } from "motion/react";
import { useEffect, useRef } from "react";

import { cn } from "./lib/cn";
import { loadThemeFromConfig } from "./lib/theme";
import { AppShell } from "./components/AppShell";
import { BrandMark } from "./components/BrandMark";
import { CallPrompt } from "./components/CallPrompt";
import { Cards } from "./components/Cards";
import { MeetingRoute } from "./components/MeetingRoute";
import { ModeToast } from "./components/ModeToast";
import { SignedOutScreen } from "./components/SignedOutScreen";
import { StatusBar } from "./components/StatusBar";
import {
  bootOverlay,
  liveMeeting,
  overlayDrag,
  overlayFit,
  overlayRegions,
  useOverlay,
} from "./state/overlay";
import { initSettings } from "./state/settings";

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
  useEffect(() => {
    let sent = "";
    let queued = false;
    const report = () => {
      queued = false;
      const regions = Array.from(
        document.querySelectorAll(
          ".statusbar, .shell-region, button, a[href], input, select, textarea",
        ),
      )
        .concat(
          Array.from(document.querySelectorAll(".tab-panel")).filter(
            (el) => el.scrollHeight > el.clientHeight + 1,
          ),
        )
        .map((el) => el.getBoundingClientRect())
        .filter((box) => box.width > 0 && box.height > 0)
        .map((box) => [box.x, box.y, box.width, box.height]);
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
    const timer = window.setInterval(report, 150);
    soon();
    return () => window.clearInterval(timer);
  }, [route, signedIn, booted]);

  // Every drag handle moves the window (the status bar or the sidebar header).
  useEffect(() => {
    const handles = Array.from(document.querySelectorAll<HTMLElement>("[data-drag-handle]"));
    if (!handles.length) return;
    const onMouseDown = (event: MouseEvent) => {
      if (event.button !== 0) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("button, a, input, select, textarea, [contenteditable]")) return;
      overlayDrag();
    };
    handles.forEach((handle) => handle.addEventListener("mousedown", onMouseDown));
    return () =>
      handles.forEach((handle) => handle.removeEventListener("mousedown", onMouseDown));
  }, [route, signedIn, booted]);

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
      ) : !signedIn ? (
        <SignedOutScreen />
      ) : route === "meeting" ? (
        <>
          <StatusBar />
          <Cards />
          <ModeToast />
          <CallPrompt />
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
          <CallPrompt />
          <AppShell />
        </motion.div>
      )}
    </div>
  );
}
