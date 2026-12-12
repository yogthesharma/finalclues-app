import { Calendar, ChevronRight, Folder, PencilLine, Plus } from "lucide-react";

import { cn } from "../../lib/cn";
import { creditsSummary, minutesLeftLabel } from "../../lib/format";
import type { Connection } from "../../lib/types";
import { openBuyPage, openFolderPicker, startMeeting, useOverlay } from "../../state/overlay";
import { saveKey, useSettings } from "../../state/settings";
import { MeetingSummaryRow, SeriesRow } from "../MeetingList";
import { AiMark } from "../ui/AiMark";
import { Button } from "../ui/Button";
import { Stagger, StaggerItem } from "../ui/Stagger";

const CONNECTION_LABELS: Record<Connection, string> = {
  connecting: "Connecting…",
  connected: "Connected",
  reconnecting: "Reconnecting…",
  offline: "Offline",
};

function StatusLine(): React.ReactElement {
  const connection = useOverlay((s) => (s.overlay.connection || "connecting") as Connection);
  const listening = useOverlay((s) => Boolean(s.overlay.listening));
  const balance = useOverlay((s) => s.overlay.balance);
  const balanceWarning = useOverlay((s) => s.overlay.balanceWarning);

  const label = listening ? "Listening" : (CONNECTION_LABELS[connection] ?? "Connecting…");
  const tone = listening
    ? "bg-brand-lime"
    : connection === "connected"
      ? "bg-success"
      : connection === "offline" || connection === "reconnecting"
        ? "bg-destructive"
        : "bg-muted-foreground";

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted-foreground">
      <span className="inline-flex items-center gap-1.5">
        <span className={cn("inline-block size-1.5 rounded-full", tone)} aria-hidden="true" />
        {label}
      </span>
      {balance && (
        <span className={balanceWarning ? "text-warning-foreground" : undefined}>
          {balance}
        </span>
      )}
    </div>
  );
}

/** The quick-meeting mode the user starts in, persisted to the config. */
function ModeChoice(): React.ReactElement {
  const mode = useSettings((s) => s.config["meeting.quick_mode"]?.value) || "assist";
  const options = [
    { value: "assist", label: "Assist", icon: <AiMark size={14} /> },
    {
      value: "notes",
      label: "Notes",
      icon: <PencilLine size={14} strokeWidth={1.75} aria-hidden="true" />,
    },
  ];
  return (
    <div role="radiogroup" aria-label="Quick meeting mode" className="flex flex-wrap gap-2">
      {options.map((option) => {
        const active = mode === option.value;
        return (
          <Button
            key={option.value}
            role="radio"
            aria-checked={active}
            variant={active ? "lime" : "secondary"}
            size="sm"
            className="gap-1.5"
            onClick={() => {
              if (!active) void saveKey("meeting.quick_mode", option.value).catch(() => {});
            }}
          >
            {option.icon}
            {option.label}
          </Button>
        );
      })}
    </div>
  );
}

function CreditsCard(): React.ReactElement {
  const account = useSettings((s) => s.account);
  const credits = useSettings((s) => s.credits);
  const line = creditsSummary(account, credits);
  const assist = minutesLeftLabel(credits?.minsLeftAssist);
  const notes = minutesLeftLabel(credits?.minsLeftNotes);
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2 text-sm">
        <span className="text-muted-foreground">Credits</span>
        <span className="truncate font-semibold">{line || "—"}</span>
      </div>
      {(assist || notes) && (
        <p className="text-xs text-muted-foreground">
          {[assist && `Assist ${assist}`, notes && `Notes ${notes}`].filter(Boolean).join(" · ")}
        </p>
      )}
    </div>
  );
}

/** The Home page's meeting defaults and credits, kept from the old home. */
function DefaultsRow(): React.ReactElement {
  const account = useSettings((s) => s.account);
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <section className="flex flex-col gap-2 rounded-[12px] border border-border bg-card p-3">
        <div className="flex flex-col gap-0.5">
          <h2 className="font-heading text-base font-medium">Quick meeting mode</h2>
          <p className="text-xs text-muted-foreground">
            Notes transcribes only; Assist answers live.
          </p>
        </div>
        <ModeChoice />
      </section>
      <section className="flex flex-col gap-2 rounded-[12px] border border-border bg-card p-3">
        <div className="flex items-center justify-between gap-2">
          <h2 className="font-heading text-base font-medium">Account</h2>
          <Button
            variant="ghost"
            size="sm"
            disabled={!account?.buyUrl}
            title={account?.buyUrl ? undefined : "Set account.site_url to add credits"}
            onClick={openBuyPage}
          >
            Add credits
          </Button>
        </div>
        <CreditsCard />
      </section>
    </div>
  );
}

/**
 * Home: a quick overview of the account and the newest meetings, plus the two
 * ways to start a meeting. The fuller lists live on the Series and Meetings
 * pages.
 */
export function HomePage({
  onShowMeetings,
  onShowSeries,
  onOpenSeries,
}: {
  onShowMeetings: () => void;
  onShowSeries: () => void;
  onOpenSeries: (id: string) => void;
}): React.ReactElement {
  const meetings = useOverlay((s) => s.meetings);
  const list = Array.isArray(meetings.meetings) ? meetings.meetings : [];
  const folders = (meetings.folders ?? [])
    .slice()
    .sort((a, b) => String(a.name ?? "").localeCompare(String(b.name ?? "")));

  const recent = list
    .slice()
    .sort((a, b) => (Number(b.created) || 0) - (Number(a.created) || 0))
    .slice(0, 5);

  const counts = (folderId: string) =>
    list.filter(
      (meeting) => !meeting.folderAuto && meeting.folderId === folderId,
    ).length;

  return (
    <section aria-label="Home" className="shell-page flex flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h1 className="font-heading text-xl leading-tight font-medium">Home</h1>
        <StatusLine />
      </div>

      <div className="home-actions flex flex-wrap items-center gap-2">
        <Button variant="primary" onClick={() => void startMeeting(null)}>
          <Plus size={14} strokeWidth={1.75} aria-hidden="true" />
          New meeting
        </Button>
        <Button
          variant="secondary"
          aria-haspopup="dialog"
          data-tooltip="Pick or create a series, then start a meeting in it"
          onClick={openFolderPicker}
        >
          <Folder size={14} strokeWidth={1.75} aria-hidden="true" />
          Series meeting
        </Button>
      </div>

      <DefaultsRow />

      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <h2 className="font-heading text-base font-medium">Recent meetings</h2>
          <Button variant="ghost" size="sm" onClick={onShowMeetings}>
            View all
            <ChevronRight size={14} strokeWidth={1.75} aria-hidden="true" />
          </Button>
        </div>
        {recent.length === 0 ? (
          <EmptyState
            title="No meetings yet"
            hint={
              <>
                Press <strong>New meeting</strong> (or <code>fclues listen</code>) to start
                one.
              </>
            }
          />
        ) : (
          <Stagger className="flex flex-col gap-1.5">
            {recent.map((meeting) => (
              <StaggerItem key={meeting.id}>
                <MeetingSummaryRow meeting={meeting} />
              </StaggerItem>
            ))}
          </Stagger>
        )}
      </div>

      <div className="flex flex-col gap-2">
        <div className="flex items-center justify-between gap-2">
          <h2 className="font-heading text-base font-medium">Series</h2>
          <Button variant="ghost" size="sm" onClick={onShowSeries}>
            View all
            <ChevronRight size={14} strokeWidth={1.75} aria-hidden="true" />
          </Button>
        </div>
        {folders.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            A Series is a recurring meeting — a daily scrum, a weekly review — that remembers
            earlier meetings. Create one from the Series page.
          </p>
        ) : (
          <Stagger className="flex flex-col gap-1.5">
            {folders.slice(0, 4).map((folder) => (
              <StaggerItem key={folder.id}>
                <SeriesRow
                  series={folder}
                  count={counts(folder.id)}
                  onOpen={() => onOpenSeries(folder.id)}
                  startInSeries={() => void startMeeting(folder.id)}
                />
              </StaggerItem>
            ))}
          </Stagger>
        )}
      </div>
    </section>
  );
}

export function EmptyState({
  title,
  hint,
}: {
  title: string;
  hint: React.ReactNode;
}): React.ReactElement {
  return (
    <div className="flex flex-col items-center justify-center gap-2 px-4 py-6 text-center">
      <div className="empty-media grid size-9 place-items-center rounded-[10px] border border-border bg-muted/65 text-foreground shadow-sm">
        <Calendar size={18} strokeWidth={1.75} aria-hidden="true" />
      </div>
      <p className="font-heading text-lg font-medium">{title}</p>
      <p className="max-w-[34ch] text-sm text-muted-foreground">{hint}</p>
    </div>
  );
}

