import {
  ArrowUpRight,
  ChevronDown,
  ChevronLeft,
  Search,
  CreditCard,
  Folder,
  Plus,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";

import { cn } from "../lib/cn";
import { crossfade } from "../lib/fluid";
import { creditsSummary } from "../lib/format";
import {
  filterSeries,
  isCallPrompt,
  lastUsedLabel,
  nextHighlight,
  seriesButton,
  seriesChoices,
  startKeyCommand,
  startTitle,
  type StartCommand,
  type StartStep,
} from "../lib/startCard";
import type { Connection } from "../lib/types";
import { track } from "../lib/sentry";
import { trackUpgradeClicked } from "../lib/upgrade";
import {
  closeWindow,
  continueCall,
  createFolderAndStart,
  dismissCallPrompt,
  goBack,
  loadMeetings,
  newCallMeeting,
  openBuyPage,
  openSettings,
  openUrl,
  startMeeting,
  useOverlay,
} from "../state/overlay";
import { loadAccount, loadCredits, useSettings } from "../state/settings";
import { Button } from "./ui/Button";
import { IconButton } from "./ui/IconButton";
import { Kbd } from "./ui/Kbd";
import { SettingsRoute } from "./SettingsRoute";
import { Spinner } from "./ui/Spinner";

const CONNECTION_LABELS: Record<Connection, string> = {
  connecting: "Connecting…",
  connected: "Connected",
  reconnecting: "Reconnecting…",
  offline: "Offline",
};

/** Where history and Series live now: the account dashboard. */
const DASHBOARD_URL = "https://finalclues.com/account/";

/** One of the two big start buttons. */
function StartButton({
  label,
  hint,
  keys,
  icon,
  primary,
  onClick,
}: {
  label: string;
  hint: string;
  keys: string;
  icon: React.ReactNode;
  primary: boolean;
  onClick: () => void;
}): React.ReactElement {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "flex h-[68px] min-w-0 flex-1 flex-col justify-between rounded-[14px] border p-3 text-left outline-none transition-[background-color,border-color,transform] duration-150 ease-out active:scale-[0.99] focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background",
        primary
          ? "border-transparent bg-primary text-primary-foreground hover:bg-primary/90"
          : "border-input bg-transparent text-foreground hover:border-foreground/22 hover:bg-muted",
      )}
    >
      <span className="flex min-w-0 items-center gap-1.5">
        <span
          className={cn(
            "shrink-0",
            primary ? "text-primary-foreground/80" : "text-muted-foreground",
          )}
          aria-hidden="true"
        >
          {icon}
        </span>
        <span className="truncate text-sm font-medium">{label}</span>
      </span>
      <span className="flex min-w-0 items-center justify-between gap-2">
        <span
          className={cn(
            "truncate text-xs",
            primary ? "text-primary-foreground/70" : "text-muted-foreground",
          )}
        >
          {hint}
        </span>
        <Kbd
          aria-hidden="true"
          className={cn(
            primary && "bg-primary-foreground/15 text-primary-foreground/85",
          )}
        >
          {keys}
        </Kbd>
      </span>
    </button>
  );
}

/**
 * The home screen: the overlay itself, with no card inside it.
 *
 * Collapsed (the default) it is two big buttons — New meeting (N) and Series
 * meeting (S), or Continue <Series> (C) when the detected call has a suggested
 * Series, with "Other Series" (S) beside it — a one-line title when a call is
 * detected, and the expander. Expanded (`route === "settings"`, also reached by
 * `openSettings()` from the tray, the shortcut or the CLI) the same panel grows
 * to show the account links and every settings section inline, scrolled to the
 * requested one. The Series picker replaces the two buttons in place: search the
 * Series, or type a new name to create one, and the meeting starts in it.
 */
export function StartCard(): React.ReactElement {
  const reduced = Boolean(useReducedMotion());
  const call = useOverlay((s) => s.overlay.call);
  const meetings = useOverlay((s) => s.meetings);
  const meetingsLoaded = useOverlay((s) => s.meetingsLoaded);
  const homeError = useOverlay((s) => s.homeError);
  const connection = useOverlay(
    (s) => (s.overlay.connection || "connecting") as Connection,
  );
  const listening = useOverlay((s) => Boolean(s.overlay.listening));
  const expanded = useOverlay((s) => s.route === "settings");
  const account = useSettings((s) => s.account);
  const credits = useSettings((s) => s.credits);

  const [step, setStep] = useState<StartStep>("start");
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);

  // Credits and the dashboard URL come from the account read (as in settings).
  useEffect(() => {
    void loadAccount();
    void loadCredits();
  }, []);

  // The Series list is the meetings store; a cold start on home must load it.
  useEffect(() => {
    if (!meetingsLoaded) void loadMeetings();
  }, [meetingsLoaded]);

  const series = useMemo(() => seriesChoices(meetings), [meetings]);
  const choices = useMemo(() => filterSeries(series, query), [series, query]);
  const callUp = isCallPrompt(call);
  const title = startTitle(call);
  const action = seriesButton(call);

  // A new search starts at the first row; the field takes focus on step 2.
  useEffect(() => {
    setHighlight(0);
  }, [query]);
  useEffect(() => {
    if (step === "series") searchRef.current?.focus();
  }, [step]);

  const run = useCallback(
    (command: StartCommand) => {
      switch (command.kind) {
        case "continue":
          continueCall(command.folderId);
          break;
        case "new-meeting":
          if (callUp) newCallMeeting();
          else void startMeeting(null);
          break;
        case "series":
          setStep("series");
          setQuery("");
          setHighlight(0);
          break;
        case "dismiss":
          dismissCallPrompt();
          break;
        case "hide":
          closeWindow();
          break;
        case "expand":
          // The settings route IS the expanded home: it also takes the
          // keyboard, which the settings fields need.
          openSettings();
          break;
        case "collapse":
          goBack();
          break;
        case "back":
          setStep("start");
          setQuery("");
          break;
        case "move":
          setHighlight((index) =>
            nextHighlight(index, command.delta, choices.length),
          );
          break;
        case "start":
          if (callUp) continueCall(command.id);
          else void startMeeting(command.id);
          break;
        case "create":
          createFolderAndStart(command.name);
          break;
      }
    },
    [callUp, choices.length],
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      const inField = Boolean(
        target &&
          (target.isContentEditable ||
            (typeof target.closest === "function" &&
              target.closest("input, textarea, select, [contenteditable]"))),
      );
      const command = startKeyCommand({
        step,
        key: event.key,
        call,
        choices,
        highlight,
        inField,
        expanded,
      });
      if (!command) return;
      event.preventDefault();
      run(command);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [step, call, choices, highlight, expanded, run]);

  const who = account?.email || "Signed in";
  const creditsLine = creditsSummary(account, credits);
  const dashboardUrl = account?.buyUrl || DASHBOARD_URL;
  // "Connected" is the normal state, so it is never spelled out; only a
  // problem (or a connection still starting) is named.
  const status = listening
    ? "Listening"
    : connection === "connected"
      ? ""
      : (CONNECTION_LABELS[connection] ?? "Connecting…");
  const tone = listening
    ? "bg-brand-lime"
    : connection === "connected"
      ? "bg-success"
      : connection === "offline" || connection === "reconnecting"
        ? "bg-destructive"
        : "bg-muted-foreground";

  const fade = crossfade(reduced);

  return (
    <section aria-label="Start a meeting" className="flex flex-col gap-3">
      {/* The detected call, on its own line only while one is offered. */}
      <AnimatePresence initial={false}>
        {callUp && (
          <motion.p
            key="call"
            {...fade}
            className="flex min-w-0 items-center gap-1.5 text-sm text-muted-foreground"
            aria-live="polite"
          >
            <span className="relative flex size-2 shrink-0" aria-hidden="true">
              <span className="absolute inline-flex size-full rounded-full bg-info/60 motion-safe:animate-ping" />
              <span className="relative inline-flex size-2 rounded-full bg-info" />
            </span>
            <span className="truncate" data-tooltip={title}>
              {title}
            </span>
          </motion.p>
        )}
      </AnimatePresence>

      <AnimatePresence initial={false} mode="popLayout">
        {step === "series" ? (
          <motion.div
            key="series"
            {...fade}
            className="flex flex-col gap-2.5"
            aria-label="Series meeting"
          >
            <div className="flex items-center gap-1">
              <IconButton
                label="Back"
                tooltip="Back (Esc)"
                size="sm"
                onClick={() => run({ kind: "back" })}
              >
                <ChevronLeft size={16} strokeWidth={1.75} aria-hidden="true" />
              </IconButton>
              <h1 className="min-w-0 flex-1 truncate font-heading text-base leading-tight font-medium">
                Choose a Series
              </h1>
              {meetingsLoaded && series.length > 0 && (
                <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
                  {series.length}
                </span>
              )}
            </div>

            <label className="flex h-10 items-center gap-2 rounded-[12px] border border-input bg-background/60 px-3 transition-colors duration-150 focus-within:border-foreground/30 focus-within:ring-2 focus-within:ring-ring/60">
              <Search
                size={15}
                strokeWidth={1.75}
                aria-hidden="true"
                className="shrink-0 text-muted-foreground"
              />
              <input
                ref={searchRef}
                value={query}
                placeholder="Search or name a new Series"
                aria-label="Search or name a new Series"
                onChange={(event) => setQuery(event.target.value)}
                className="h-full min-w-0 flex-1 bg-transparent text-sm text-foreground outline-none placeholder:text-muted-foreground"
              />
            </label>

            {!meetingsLoaded ? (
              <p className="flex items-center gap-2 px-1 py-3 text-sm text-muted-foreground">
                <Spinner size={14} />
                Loading your Series…
              </p>
            ) : choices.length === 0 ? (
              <div className="flex flex-col items-center gap-1 rounded-[12px] border border-dashed border-border px-4 py-5 text-center">
                <p className="text-sm font-medium text-foreground">No Series yet</p>
                <p className="text-xs text-muted-foreground">
                  Type a name, like “Daily standup”, and press Enter.
                </p>
              </div>
            ) : (
              <ul
                role="listbox"
                aria-label="Series"
                className="shell-scroll -mx-1 flex max-h-64 flex-col gap-0.5 overflow-y-auto px-1"
              >
                {choices.map((choice, index) => {
                  const active = index === highlight;
                  const meta = choice.create
                    ? "Create and start"
                    : [
                        choice.count
                          ? `${choice.count} meeting${choice.count === 1 ? "" : "s"}`
                          : "No meetings yet",
                        lastUsedLabel(choice.usedAt),
                        choice.memory === false ? "Memory off" : "",
                      ]
                        .filter(Boolean)
                        .join(" · ");
                  return (
                    <li
                      key={choice.create ? "create" : choice.id}
                      role="presentation"
                    >
                      <button
                        type="button"
                        role="option"
                        aria-selected={active}
                        onMouseEnter={() => setHighlight(index)}
                        onClick={() =>
                          run(
                            choice.create
                              ? { kind: "create", name: choice.name }
                              : { kind: "start", id: choice.id },
                          )
                        }
                        className={cn(
                          "group flex w-full min-w-0 items-center gap-2.5 rounded-[12px] px-2 py-1.5 text-left outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-ring",
                          active ? "bg-muted" : "hover:bg-muted/50",
                        )}
                      >
                        <span
                          aria-hidden="true"
                          className={cn(
                            "inline-flex size-8 shrink-0 items-center justify-center rounded-[10px] text-sm font-medium",
                            choice.create
                              ? "border border-dashed border-foreground/25 text-muted-foreground"
                              : "bg-primary/10 text-primary",
                          )}
                        >
                          {choice.create ? (
                            <Plus size={15} strokeWidth={1.75} />
                          ) : (
                            (choice.name.trim()[0] ?? "S").toUpperCase()
                          )}
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col">
                          <span className="truncate text-sm font-medium text-foreground">
                            {choice.create ? `New Series “${choice.name}”` : choice.name}
                          </span>
                          <span className="truncate text-xs text-muted-foreground">
                            {meta}
                          </span>
                        </span>
                        <span
                          aria-hidden="true"
                          className={cn(
                            "shrink-0 transition-opacity duration-150",
                            active ? "opacity-100" : "opacity-0",
                          )}
                        >
                          <Kbd>↵</Kbd>
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}

            <p className="flex items-center gap-3 px-1 text-xs text-muted-foreground">
              <span className="inline-flex items-center gap-1">
                <Kbd aria-hidden="true">↑↓</Kbd> move
              </span>
              <span className="inline-flex items-center gap-1">
                <Kbd aria-hidden="true">↵</Kbd> start
              </span>
              <span className="inline-flex items-center gap-1">
                <Kbd aria-hidden="true">Esc</Kbd> back
              </span>
            </p>
          </motion.div>
        ) : (
          <motion.div
            key="choosers"
            {...fade}
            className="flex flex-col gap-2"
          >
            <div className="flex min-w-0 items-stretch gap-2">
              <StartButton
                primary={action.kind !== "continue"}
                icon={<Plus size={16} strokeWidth={1.75} />}
                label="New meeting"
                hint={callUp ? "Start a quick call" : "Quick meeting"}
                keys="N"
                onClick={() => run({ kind: "new-meeting" })}
              />
              <StartButton
                primary={action.kind === "continue"}
                icon={<Folder size={16} strokeWidth={1.75} />}
                label={action.label}
                hint={
                  action.kind === "continue"
                    ? "Series meeting"
                    : "Choose a Series"
                }
                keys={action.key}
                onClick={() =>
                  run(
                    action.kind === "continue"
                      ? { kind: "continue", folderId: action.folderId }
                      : { kind: "series" },
                  )
                }
              />
              <button
                type="button"
                aria-expanded={expanded}
                aria-controls="home-expanded"
                aria-label={expanded ? "Show less" : "More: dashboard and settings"}
                data-tooltip={expanded ? "Show less (E)" : "More (E)"}
                onClick={() => run({ kind: expanded ? "collapse" : "expand" })}
                className={cn(
                  "inline-flex w-11 shrink-0 items-center justify-center rounded-[14px] border text-muted-foreground outline-none transition-[background-color,border-color,color] duration-150 ease-out hover:border-foreground/22 hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background",
                  expanded ? "border-foreground/22 bg-muted text-foreground" : "border-input",
                )}
              >
                <motion.span
                  className="inline-flex"
                  animate={{ rotate: expanded ? 180 : 0 }}
                  transition={reduced ? { duration: 0 } : { duration: 0.2, ease: "easeOut" }}
                  aria-hidden="true"
                >
                  <ChevronDown size={18} strokeWidth={1.75} />
                </motion.span>
              </button>
            </div>

            {(callUp || action.kind === "continue") && (
              <div className="flex items-center justify-between gap-2">
                {action.kind === "continue" ? (
                  <button
                    type="button"
                    onClick={() => run({ kind: "series" })}
                    className="inline-flex items-center gap-1.5 rounded-full px-1 text-xs text-muted-foreground outline-none transition-colors duration-150 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    Other Series
                    <Kbd aria-hidden="true">S</Kbd>
                  </button>
                ) : (
                  <span />
                )}
                {callUp && (
                  <button
                    type="button"
                    onClick={() => run({ kind: "dismiss" })}
                    className="inline-flex items-center gap-1.5 rounded-full px-1 text-xs text-muted-foreground outline-none transition-colors duration-150 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    Not now
                    <Kbd aria-hidden="true">Esc</Kbd>
                  </button>
                )}
              </div>
            )}
          </motion.div>
        )}
      </AnimatePresence>

      <AnimatePresence initial={false}>
        {expanded && (
          <motion.div
            key="expanded"
            id="home-expanded"
            {...fade}
            className="flex flex-col gap-3 border-t border-border pt-3"
          >
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
              <Button
                variant="ghost"
                size="sm"
                className="gap-1 px-1.5 text-muted-foreground hover:text-foreground"
                onClick={() => openUrl(dashboardUrl)}
              >
                Dashboard
                <ArrowUpRight size={12} strokeWidth={1.75} aria-hidden="true" />
              </Button>
              <Button
                variant="ghost"
                size="sm"
                className="gap-1 px-1.5 text-muted-foreground hover:text-foreground"
                onClick={() => {
                  trackUpgradeClicked("settings", track);
                  openBuyPage();
                }}
              >
                <CreditCard size={12} strokeWidth={1.75} aria-hidden="true" />
                Buy credits
              </Button>
              <span
                className="inline-flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground"
                title={[who, status, creditsLine].filter(Boolean).join(" · ")}
              >
                <span
                  className={cn(
                    "inline-block size-1.5 shrink-0 rounded-full",
                    tone,
                  )}
                  aria-hidden="true"
                />
                <span className="truncate">
                  {[status, creditsLine].filter(Boolean).join(" · ")}
                </span>
              </span>
              {account?.email && (
                <span className="min-w-0 max-w-full truncate text-xs text-muted-foreground/80">
                  {account.email}
                </span>
              )}
            </div>

            <div className="shell-scroll flex max-h-[calc(var(--max-height,720px)-220px)] min-h-0 flex-col overflow-y-auto pr-1">
              <SettingsRoute />
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {homeError && (
        <p role="alert" className="text-xs leading-relaxed text-destructive">
          {homeError}
        </p>
      )}
    </section>
  );
}
