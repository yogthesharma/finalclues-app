import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  CalendarDays,
  Folder,
  Home,
  Plus,
  Settings,
  X,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import { invoke } from "../lib/bridge";
import { cn } from "../lib/cn";
import { creditsSummary } from "../lib/format";
import type { Connection } from "../lib/types";
import { openSeries, setPage, useNav } from "../state/nav";
import {
  closeWindow,
  loadMeetings,
  openMeeting,
  startMeeting,
  useOverlay,
} from "../state/overlay";
import { loadSettings, useSettings } from "../state/settings";
import { BrandMark } from "./BrandMark";
import { SeriesPickerDialog } from "./MeetingList";
import { HomePage } from "./shell/HomePage";
import { MeetingsPage } from "./shell/MeetingsPage";
import { SeriesPage } from "./shell/SeriesPage";
import {
  SETTINGS_FIELDS,
  SETTINGS_SECTIONS,
  SettingsRoute,
} from "./SettingsRoute";
import { Button } from "./ui/Button";
import { DrillSidebar, type DrillItem, type DrillPanel } from "./ui/DrillSidebar";

const CONNECTION_LABELS: Record<Connection, string> = {
  connecting: "Connecting…",
  connected: "Connected",
  reconnecting: "Reconnecting…",
  offline: "Offline",
};

/** Track a media query, so the sidebar can collapse itself on a narrow window. */
function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const list = window.matchMedia(query);
    const update = () => setMatches(list.matches);
    update();
    list.addEventListener("change", update);
    return () => list.removeEventListener("change", update);
  }, [query]);
  return matches;
}

function SidebarFooter({ collapsed }: { collapsed: boolean }): React.ReactElement {
  const account = useSettings((s) => s.account);
  const credits = useSettings((s) => s.credits);
  const email = useOverlay((s) => s.overlay.email);
  const connection = useOverlay(
    (s) => (s.overlay.connection || "connecting") as Connection,
  );
  const listening = useOverlay((s) => Boolean(s.overlay.listening));

  const who = account?.email || email || "Signed in";
  const line = creditsSummary(account, credits);
  const label = listening ? "Listening" : (CONNECTION_LABELS[connection] ?? "Connecting…");
  const tone = listening
    ? "bg-brand-lime"
    : connection === "connected"
      ? "bg-success"
      : connection === "offline" || connection === "reconnecting"
        ? "bg-destructive"
        : "bg-muted-foreground";

  if (collapsed) {
    return (
      <div className="flex flex-col items-center gap-1.5 border-t border-border pt-2">
        <span
          role="status"
          aria-label={label}
          data-tooltip={label}
          className={cn("inline-block size-2 rounded-full", tone)}
        />
        <button
          type="button"
          onClick={closeWindow}
          aria-label="Hide the overlay"
          data-tooltip="Hide"
          className="inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <X size={16} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-1.5 border-t border-border pt-2">
      <div className="min-w-0 px-2">
        <p className="truncate text-sm font-medium text-foreground" title={who}>
          {who}
        </p>
        {line && (
          <p className="truncate text-xs text-muted-foreground" title={line}>
            {line}
          </p>
        )}
      </div>
      <div className="flex items-center justify-between gap-2 px-1">
        <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
          <span className={cn("inline-block size-1.5 rounded-full", tone)} aria-hidden="true" />
          {label}
        </span>
        <button
          type="button"
          onClick={closeWindow}
          aria-label="Hide the overlay"
          data-tooltip="Hide"
          className="inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <X size={16} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
    </div>
  );
}

/**
 * The signed-in shell: a collapsible sidebar (a stack of drill-in panels) and
 * the page content. Settings is a real route, so it is derived from the overlay
 * route; Home, Series and Meetings are the shell's own pages.
 */
export function AppShell(): React.ReactElement {
  const reduced = useReducedMotion();
  const narrow = useMediaQuery("(max-width: 519px)");
  const [manualCollapsed, setManualCollapsed] = useState(false);
  const collapsed = narrow || manualCollapsed;

  const route = useOverlay((s) => s.route);
  const currentSection = useOverlay((s) => s.currentSection);
  const meetings = useOverlay((s) => s.meetings);
  const meetingsLoaded = useOverlay((s) => s.meetingsLoaded);
  const navPage = useNav((s) => s.page);
  const seriesId = useNav((s) => s.seriesId);

  const settingsPage = route === "settings";
  const page = settingsPage ? "settings" : navPage;
  const activeSection =
    currentSection === "notice" ? "account" : (currentSection ?? null);

  // The section a drilled-in sidebar panel is showing (kept locally so going
  // back returns to the sections list without moving the form).
  const [drilledSection, setDrilledSection] = useState<string | null>(null);

  useEffect(() => {
    void loadSettings();
  }, []);

  // The Home overview and the Series/Meetings pages need the list even when the
  // route never changed (a cold start on `home` skips the navigate path).
  useEffect(() => {
    if (!meetingsLoaded) void loadMeetings();
  }, [meetingsLoaded]);

  useEffect(() => {
    if (!settingsPage) {
      setDrilledSection(null);
      return;
    }
    if (currentSection) {
      setDrilledSection(currentSection === "notice" ? "account" : currentSection);
    }
  }, [settingsPage, currentSection]);

  const folders = useMemo(
    () =>
      (meetings.folders ?? [])
        .slice()
        .sort((a, b) => String(a.name ?? "").localeCompare(String(b.name ?? ""))),
    [meetings.folders],
  );
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];
  const countIn = (folderId: string) =>
    list.filter((meeting) => !meeting.folderAuto && meeting.folderId === folderId).length;

  const goRoute = (next: "home" | "settings", section: string | null = null) => {
    void invoke("overlay_navigate", { route: next, section }).catch(() => {});
  };

  const onHome = () => {
    setPage("home");
    if (settingsPage) goRoute("home");
  };
  const onSeries = () => {
    openSeries(null);
    if (settingsPage) goRoute("home");
  };
  const onMeetings = () => {
    setPage("meetings");
    if (settingsPage) goRoute("home");
  };
  const onSettings = () => goRoute("settings");

  const scrollToField = (id: string) => {
    const target =
      document.getElementById(`settings-field-${id}`) ??
      document.getElementById(`settings-section-${id}`);
    target?.scrollIntoView({
      block: "nearest",
      behavior: reduced ? "auto" : "smooth",
    });
  };

  // ── The sidebar panel stack ──────────────────────────────────────────────

  const rootItems: DrillItem[] = [
    {
      id: "home",
      label: "Home",
      icon: <Home size={18} strokeWidth={1.75} />,
      onSelect: onHome,
      active: page === "home",
    },
    {
      id: "series",
      label: "Series",
      icon: <Folder size={18} strokeWidth={1.75} />,
      onSelect: onSeries,
      active: page === "series",
      drillable: true,
      trailing: folders.length ? <span className="text-xs tabular-nums">{folders.length}</span> : undefined,
    },
    {
      id: "meetings",
      label: "Meetings",
      icon: <CalendarDays size={18} strokeWidth={1.75} />,
      onSelect: onMeetings,
      active: page === "meetings",
      drillable: true,
    },
    {
      id: "settings",
      label: "Settings",
      icon: <Settings size={18} strokeWidth={1.75} />,
      onSelect: onSettings,
      active: settingsPage,
    },
  ];

  const rootHeader = collapsed ? (
    <div className="mb-1 flex justify-center">
      <button
        type="button"
        onClick={() => void startMeeting(null)}
        aria-label="Quick meeting"
        data-tooltip="Quick meeting"
        className="inline-flex size-9 cursor-pointer items-center justify-center rounded-full bg-primary text-primary-foreground outline-none transition-transform duration-150 hover:scale-[1.03] active:scale-[0.98] focus-visible:ring-2 focus-visible:ring-ring"
      >
        <Plus size={16} strokeWidth={1.75} aria-hidden="true" />
      </button>
    </div>
  ) : (
    <div className="mb-1">
      <Button
        variant="primary"
        size="sm"
        className="w-full justify-center"
        onClick={() => void startMeeting(null)}
      >
        <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
        Quick meeting
      </Button>
    </div>
  );

  const panels: DrillPanel[] = [
    { id: "root", title: "Home", header: rootHeader, items: rootItems },
  ];

  if (page === "series") {
    panels.push({
      id: "series",
      title: "Series",
      items: folders.map((folder) => ({
        id: folder.id,
        label: folder.name || "Series",
        icon: <Folder size={18} strokeWidth={1.75} />,
        drillable: true,
        active: seriesId === folder.id,
        trailing: (
          <span className="text-xs text-muted-foreground tabular-nums">
            {countIn(folder.id)}
          </span>
        ),
        onSelect: () => openSeries(folder.id),
      })),
      body: folders.length ? undefined : (
        <p className="px-3 py-2 text-xs text-muted-foreground">No series yet.</p>
      ),
    });
    if (seriesId) {
      const series = folders.find((folder) => folder.id === seriesId);
      const items = list.filter(
        (meeting) => !meeting.folderAuto && meeting.folderId === seriesId,
      );
      panels.push({
        id: `series:${seriesId}`,
        title: series?.name || "Series",
        parentLabel: "Series",
        items: items.map((meeting) => ({
          id: meeting.id,
          label: meeting.title || "Meeting",
          onSelect: () => void openMeeting(meeting.id),
        })),
        body: items.length ? undefined : (
          <p className="px-3 py-2 text-xs text-muted-foreground">No meetings yet.</p>
        ),
      });
    }
  }

  if (page === "meetings") {
    const recent = list
      .slice()
      .sort((a, b) => (Number(b.created) || 0) - (Number(a.created) || 0));
    panels.push({
      id: "meetings",
      title: "Meetings",
      items: recent.map((meeting) => ({
        id: meeting.id,
        label: meeting.title || "Meeting",
        onSelect: () => void openMeeting(meeting.id),
      })),
      body: recent.length ? undefined : (
        <p className="px-3 py-2 text-xs text-muted-foreground">No meetings yet.</p>
      ),
    });
  }

  if (settingsPage) {
    panels.push({
      id: "settings",
      title: "Settings",
      items: SETTINGS_SECTIONS.map((section) => ({
        id: section.id,
        label: section.label,
        icon: section.icon,
        drillable: true,
        active: activeSection === section.id,
        onSelect: () => {
          setDrilledSection(section.id);
          goRoute("settings", section.id);
        },
      })),
    });
    if (drilledSection) {
      const section = SETTINGS_SECTIONS.find((entry) => entry.id === drilledSection);
      const fields = SETTINGS_FIELDS[drilledSection] ?? [];
      panels.push({
        id: `settings:${drilledSection}`,
        title: section?.label ?? "Settings",
        parentLabel: "Settings",
        items: fields.map((field) => ({
          id: field.id,
          label: field.label,
          onSelect: () => scrollToField(field.id),
        })),
        body: fields.length ? undefined : (
          <p className="px-3 py-2 text-xs text-muted-foreground">Nothing here yet.</p>
        ),
      });
    }
  }

  const onBack = () => {
    if (settingsPage) {
      if (drilledSection) {
        setDrilledSection(null);
        return;
      }
      setPage("home");
      goRoute("home");
      return;
    }
    if (page === "series") {
      if (seriesId) openSeries(null);
      else setPage("home");
      return;
    }
    if (page === "meetings") setPage("home");
  };

  // ── The main content ─────────────────────────────────────────────────────

  const mainKey =
    page === "series"
      ? `series:${seriesId ?? "list"}`
      : page === "settings"
        ? "settings"
        : page;

  const content =
    page === "settings" ? (
      <SettingsRoute />
    ) : page === "series" ? (
      <SeriesPage
        seriesId={seriesId}
        onOpenSeries={(id) => openSeries(id)}
        onClose={() => openSeries(null)}
      />
    ) : page === "meetings" ? (
      <MeetingsPage />
    ) : (
      <HomePage
        onShowMeetings={() => setPage("meetings")}
        onShowSeries={() => openSeries(null)}
        onOpenSeries={(id) => openSeries(id)}
      />
    );

  const transition = reduced
    ? { duration: 0 }
    : { duration: 0.18, ease: "easeOut" as const };

  return (
    <div className="shell-root flex min-h-0 flex-col gap-2">
      <div className="shell-region flex max-h-[calc(var(--max-height,720px)-48px)] min-h-0 items-stretch gap-3">
        <DrillSidebar
          panels={panels}
          brand={{ label: "FinalClues", mark: <BrandMark /> }}
          footer={<SidebarFooter collapsed={collapsed} />}
          collapsed={collapsed}
          onToggleCollapsed={() => setManualCollapsed((value) => !value)}
          onBack={onBack}
          className="max-h-full"
        />

        <main className="shell-main relative flex min-w-0 flex-1 flex-col">
          <div className="shell-scroll flex min-h-0 flex-1 flex-col overflow-y-auto pr-1">
            <AnimatePresence mode="wait" initial={false}>
              <motion.div
                key={mainKey}
                initial={reduced ? false : { opacity: 0, y: 6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={reduced ? { opacity: 1 } : { opacity: 0, y: -6 }}
                transition={transition}
                className="flex flex-col"
              >
                {content}
              </motion.div>
            </AnimatePresence>
          </div>
        </main>
      </div>

      <SeriesPickerDialog />
    </div>
  );
}
