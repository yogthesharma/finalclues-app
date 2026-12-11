import { useEffect, useRef } from "react";

import { cn } from "./lib/cn";
import { loadThemeFromConfig } from "./lib/theme";
import { CallPrompt } from "./components/CallPrompt";
import { Cards } from "./components/Cards";
import { HomeRoute } from "./components/HomeRoute";
import { MeetingRoute } from "./components/MeetingRoute";
import { ModeToast } from "./components/ModeToast";
import { SettingsRoute } from "./components/SettingsRoute";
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
 * The overlay window: one panel with three routes. The page asks the Rust side
 * for the current state on load (`overlay_state`) and then follows
 * `overlay-state` events, so nothing emitted while the page was still loading
 * is lost.
 */
export function App(): React.ReactElement {
  const route = useOverlay((s) => s.route);
  const active = useOverlay((s) => s.active);
  const stealth = useOverlay((s) => s.overlay.stealth);
  const opacity = useOverlay((s) => s.opacity);
  const live = useOverlay((s) => liveMeeting(s));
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

  // Only controls and the header take the mouse; the rest clicks through.
  useEffect(() => {
    let sent = "";
    let queued = false;
    const report = () => {
      queued = false;
      const regions = Array.from(
        document.querySelectorAll(
          ".statusbar, button, a[href], input, select, textarea",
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
  }, [route]);

  // The whole status bar is the drag handle.
  useEffect(() => {
    const bar = document.querySelector<HTMLElement>(".statusbar");
    if (!bar) return;
    const onMouseDown = (event: MouseEvent) => {
      if (event.button !== 0) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("button, a, input, select, textarea, [contenteditable]")) return;
      overlayDrag();
    };
    bar.addEventListener("mousedown", onMouseDown);
    return () => bar.removeEventListener("mousedown", onMouseDown);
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
      <StatusBar />
      <Cards />
      <ModeToast />
      <CallPrompt />
      {route === "home" && <HomeRoute />}
      {route === "meeting" && <MeetingRoute />}
      {route === "settings" && <SettingsRoute />}
    </div>
  );
}
