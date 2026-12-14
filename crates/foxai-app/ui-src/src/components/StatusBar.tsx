import {
  ArrowLeft,
  Camera,
  Ear,
  Eye,
  EyeOff,
  Folder,
  FolderSearch,
  LoaderCircle,
  LogOut,
  Mic,
  MicOff,
  NotebookText,
  PencilLine,
  Settings,
  Trash2,
  Wallet,
  Wifi,
  WifiOff,
  X,
} from "lucide-react";

import { cn } from "../lib/cn";
import { prettyKeys } from "../lib/pretty";
import type { Connection } from "../lib/types";
import {
  activityText,
  cameraCapture,
  clearSession,
  closeWindow,
  currentRateHint,
  endMeeting,
  goBack,
  liveMeeting,
  meetingDisplayName,
  meetingMode,
  modeLabel,
  openBuyPage,
  openSaveFolder,
  openSettings,
  projectConnect,
  shareStop,
  switchMode,
  workspaceChange,
  toggleVoice,
  useOverlay,
} from "../state/overlay";
import { Badge } from "./ui/Badge";
import { AiMark } from "./ui/AiMark";
import { IconButton } from "./ui/IconButton";
import { Menu } from "./ui/Menu";
import { VisuallyHidden } from "./VisuallyHidden";

const CONNECTION_LABELS: Record<Connection, string> = {
  connecting: "Connecting…",
  connected: "Connected",
  reconnecting: "Reconnecting…",
  offline: "Offline",
};

function connectionView(
  connection: Connection,
  inMeeting: boolean,
  listening: boolean,
): { mode: string; icon: typeof Mic } {
  if (connection === "reconnecting" || connection === "offline") {
    return { mode: "error", icon: WifiOff };
  }
  if (connection === "connecting") {
    return { mode: "connecting", icon: LoaderCircle };
  }
  if (listening) {
    return { mode: "listening", icon: Mic };
  }
  if (connection === "connected") {
    return { mode: "connected", icon: Wifi };
  }
  return { mode: inMeeting ? "paused" : "connected", icon: MicOff };
}

/**
 * The slim header row: back/brand or breadcrumb on the left, status and actions
 * on the right. The whole row is the drag handle.
 */
export function StatusBar(): React.ReactElement {
  const state = useOverlay((s) => s);
  const { overlay, route, meetingReadOnly } = state;
  const inMeeting = route === "meeting";
  const live = liveMeeting(state);
  const readOnly = inMeeting && meetingReadOnly;
  const mode = meetingMode(state);
  const notes = mode === "notes";
  const cameraBusy = state.cameraBusy;
  const cameraTip = overlay.screenshotShortcut
    ? `Screenshot — ${prettyKeys(overlay.screenshotShortcut)}`
    : "Screenshot";

  const connection = (overlay.connection || "connecting") as Connection;
  const listening = inMeeting && Boolean(overlay.listening);
  const view = connectionView(connection, inMeeting, listening);
  const label = CONNECTION_LABELS[connection] ?? "Connecting…";

  const stateParts = [label];
  if (readOnly) stateParts.push("Read-only");
  else if (listening) stateParts.push("Listening");
  else if (inMeeting) stateParts.push("Paused");
  if (inMeeting && !readOnly) stateParts.push(`${modeLabel(mode)} mode`);
  const stateTitle = stateParts.filter(Boolean).join(" · ");

  const tooltip = stateParts.slice();
  if (listening) {
    const activity = activityText(state);
    if (activity) tooltip.push(activity);
    if (overlay.speechSlow) tooltip.push("Slow transcription");
  }
  if (inMeeting && !readOnly) {
    const rate = currentRateHint(state);
    if (rate) tooltip.push(rate);
  }
  if (overlay.balanceWarning) tooltip.push(overlay.balance || "Out of credits");
  const connectionTooltip = tooltip.filter(Boolean).join(" · ");

  const name = inMeeting ? meetingDisplayName(state) : "";
  const question = inMeeting ? state.topicText.trim() : "";
  const showName = Boolean(name) && name !== question;
  const showQuestion = Boolean(question);

  const memory = state.memoryUsed;
  const memoryText = memory
    ? [
        `Used notes from ${memory.count} earlier ${memory.count === 1 ? "meeting" : "meetings"}`,
        ...memory.titles.map(
          (title, index) =>
            `• ${title}${memory.dates[index] ? ` — ${memory.dates[index]}` : ""}`,
        ),
      ].join("\n")
    : "";

  const slowTip = `${overlay.speechEngine || "Speech engine"}: words appear after each pause`;
  const balanceTip = `${overlay.balance || "Out of credits"} — add credits`;

  const ConnectionIcon = view.icon;

  return (
    <header
      className="statusbar flex min-h-7 flex-1 shrink-0 items-center gap-2"
      data-drag-handle=""
    >
      {route !== "home" && !live && (
        <IconButton label="Back" onClick={goBack} className="statusbar-first">
          <ArrowLeft size={16} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
      )}

      {!inMeeting ? (
        <div className="flex shrink-0 items-center gap-2">
          <svg
            className="h-4 w-[18px] text-primary"
            viewBox="0 0 56 48"
            fill="none"
            xmlns="http://www.w3.org/2000/svg"
            aria-hidden="true"
            focusable="false"
          >
            <path
              d="M56 11.8L46.4 0H21.8L31.4 11.8L21.8 23.6L12.2 11.8L21.8 0H9.59999L0 11.8L9.59999 23.6L0 35.4L9.59999 47.2H34.3L24.6 35.4L34.3 23.6L43.9 35.4L34.3 47.2H46.4L56 35.4L46.4 23.6L56 11.8Z"
              fill="currentColor"
            />
          </svg>
          <span className="text-sm font-semibold select-none">FinalClues</span>
        </div>
      ) : (
        <nav
          aria-label="Breadcrumb"
          className="flex min-w-0 flex-1 items-center gap-1 overflow-hidden select-none"
        >
          <span className="shrink-0 text-sm font-semibold">FinalClues</span>
          {showName && (
            <>
              <span className="shrink-0 text-muted-foreground/70" aria-hidden="true">
                ›
              </span>
              <span
                className="max-w-[40%] shrink-0 truncate text-sm font-semibold"
                data-tooltip={name}
              >
                {name}
              </span>
            </>
          )}
          {showQuestion && (
            <>
              <span className="shrink-0 text-muted-foreground/70" aria-hidden="true">
                ›
              </span>
              <span
                className="min-w-0 flex-1 truncate text-sm text-primary"
                data-tooltip={question}
              >
                {question}
              </span>
            </>
          )}
          {readOnly && (
            <Badge
              variant="outline"
              className="h-5.5 shrink-0 text-[11px] tracking-[0.04em] uppercase"
              data-tooltip="Read-only saved meeting"
              role="img"
              aria-label="Read-only saved meeting"
            >
              <Eye size={12} strokeWidth={1.75} aria-hidden="true" />
            </Badge>
          )}
        </nav>
      )}

      <div className="status ml-auto flex shrink-0 items-center gap-1">
        {live && (
          <Menu
            label={`${modeLabel(mode)} mode. Switch to ${modeLabel(notes ? "assist" : "notes")}.`}
            tooltip={
              currentRateHint(state)
                ? `Notes — transcribing only · Assist — live answers · ${currentRateHint(state)}`
                : "Notes — transcribing only · Assist — live answers"
            }
            triggerClassName={cn(
              "size-7",
              notes ? "text-primary" : "text-foreground",
              notes && "surface-primary ring-1 ring-primary/40",
            )}
            trigger={
              notes ? (
                <PencilLine size={14} strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <AiMark size={14} />
              )
            }
            items={[
              {
                label: "Assist — live answers",
                icon: <AiMark size={14} />,
                onSelect: () => switchMode("assist"),
              },
              {
                label: "Notes — transcribing only",
                icon: <PencilLine size={14} strokeWidth={1.75} aria-hidden="true" />,
                onSelect: () => switchMode("notes"),
              },
              {
                label: "Clear session",
                icon: <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />,
                onSelect: clearSession,
              },
              {
                label: "End meeting",
                icon: <LogOut size={14} strokeWidth={1.75} aria-hidden="true" />,
                onSelect: () => void endMeeting(),
              },
            ]}
          />
        )}

        <span
          data-state={connection}
          data-mode={view.mode}
          role="status"
          aria-live="polite"
          tabIndex={0}
          aria-label={stateTitle}
          data-tooltip={connectionTooltip}
          className={cn(
            "relative inline-flex size-7 shrink-0 items-center justify-center rounded-full border border-input text-muted-foreground transition-colors duration-150",
            view.mode === "listening" &&
              "border-transparent bg-brand-lime text-brand-lime-ink",
            view.mode === "error" && "text-destructive",
          )}
        >
          <span
            className={cn(
              "inline-flex items-center justify-center",
              view.mode === "listening" && "animate-[pulse_2.4s_ease-in-out_infinite]",
              view.mode === "connecting" && "animate-[spin_1s_linear_infinite]",
            )}
          >
            <ConnectionIcon size={15} strokeWidth={1.75} aria-hidden="true" />
          </span>
          <span
            className={cn(
              "absolute right-1 bottom-1 size-[5px] rounded-full bg-muted-foreground shadow-[0_0_0_1px_var(--background)]",
              view.mode === "listening" &&
                "bg-brand-lime-ink shadow-[0_0_0_1px_var(--brand-lime)]",
              view.mode === "connecting" && "animate-[pulse_1.6s_ease-in-out_infinite]",
              view.mode === "error" &&
                "animate-[pulse_1.2s_ease-in-out_infinite] bg-destructive",
            )}
            aria-hidden="true"
          />
          <VisuallyHidden>{label}</VisuallyHidden>
        </span>

        {inMeeting && overlay.listening && overlay.speechSlow && (
          <Badge
            variant="warning"
            className="h-5.5"
            role="img"
            tabIndex={0}
            aria-label={slowTip}
            data-tooltip={slowTip}
          >
            <Ear size={14} strokeWidth={1.75} aria-hidden="true" />
          </Badge>
        )}

        {live && memory && memory.count > 0 && (
          <Badge
            variant="info"
            className="h-5.5 gap-[3px] px-1.5"
            role="img"
            tabIndex={0}
            aria-label={memoryText}
            data-tooltip={memoryText}
          >
            <NotebookText size={14} strokeWidth={1.75} aria-hidden="true" />
            <span className="text-[11px] leading-none font-bold">{memory.count}</span>
          </Badge>
        )}

        {overlay.shared ? (
          <Menu
            label={`Project: ${overlay.shared.name}, read-only. Disconnect or change folder.`}
            tooltip={`Project: ${overlay.shared.name} · read-only · ${overlay.shared.files} ${
              overlay.shared.files === 1 ? "file" : "files"
            }`}
            triggerClassName="h-5.5 gap-1 px-2 text-muted-foreground"
            trigger={
              <>
                <Folder size={13} strokeWidth={1.75} aria-hidden="true" />
                <span className="max-w-[9rem] truncate text-[11px] leading-none font-medium text-foreground">
                  {overlay.shared.name}
                </span>
                <span className="text-[11px] leading-none text-muted-foreground/80">
                  · read-only
                </span>
              </>
            }
            items={[
              {
                label: "Change folder…",
                icon: <Folder size={14} strokeWidth={1.75} aria-hidden="true" />,
                onSelect: () => void workspaceChange(),
              },
              {
                label: "Disconnect project",
                icon: <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />,
                onSelect: shareStop,
              },
            ]}
          />
        ) : overlay.detectedProject ? (
          <button
            type="button"
            onClick={projectConnect}
            aria-label={`${overlay.detectedProject.name} found. Connect read-only.`}
            data-tooltip={`${overlay.detectedProject.name} found — click to connect read-only`}
            className="inline-flex h-5.5 items-center gap-1 rounded-full border border-info/40 surface-info px-2 text-info-foreground hover:bg-info/16"
          >
            <FolderSearch size={13} strokeWidth={1.75} aria-hidden="true" />
            <span className="max-w-[9rem] truncate text-[11px] leading-none font-medium">
              {overlay.detectedProject.name} found · Connect
            </span>
          </button>
        ) : (
          (live || readOnly) &&
          (state.activeTab === "code" || state.coachNotes.length > 0) && (
            <span
              className="inline-flex h-5.5 items-center gap-1 rounded-full border border-input px-2 text-[11px] leading-none text-muted-foreground"
              data-tooltip="No project access — coaching from the conversation and screen only"
              role="img"
              aria-label="No project access, guidance only"
            >
              <EyeOff size={12} strokeWidth={1.75} aria-hidden="true" />
              No project access · guidance only
            </span>
          )
        )}

        {overlay.stealth && live && (
          <Badge
            variant="outline"
            className="h-5.5"
            role="img"
            tabIndex={0}
            aria-label="Stealth mode"
            data-tooltip="Stealth mode"
          >
            <EyeOff size={14} strokeWidth={1.75} aria-hidden="true" />
          </Badge>
        )}

        {overlay.balanceWarning && (
          <Badge variant="warning" className="h-5.5 p-0">
            <button
              type="button"
              aria-label={balanceTip}
              data-tooltip={balanceTip}
              onClick={openBuyPage}
              className="inline-flex size-full items-center justify-center rounded-full px-1 text-inherit hover:bg-foreground/6"
            >
              <Wallet size={14} strokeWidth={1.75} aria-hidden="true" />
            </button>
            <VisuallyHidden>{overlay.balance || "Out of credits"}</VisuallyHidden>
          </Badge>
        )}
      </div>

      <div className="toolbar flex shrink-0 items-center gap-1">
        {state.toast && (
          <span
            className="inline-flex size-7 items-center justify-center text-primary"
            role="status"
            aria-label="Screenshot taken"
            data-tooltip={state.toast}
          >
            <Camera size={16} strokeWidth={1.75} aria-hidden="true" />
          </span>
        )}
        {inMeeting && !readOnly && (
          <IconButton
            label={cameraBusy ? "Taking a screenshot" : cameraTip}
            tooltip={cameraTip}
            onClick={cameraCapture}
            disabled={cameraBusy}
            className={cn("camera-button", cameraBusy && "text-primary")}
          >
            {cameraBusy ? (
              <LoaderCircle
                size={16}
                strokeWidth={1.75}
                aria-hidden="true"
                className="animate-[spin_1s_linear_infinite]"
              />
            ) : (
              <Camera size={16} strokeWidth={1.75} aria-hidden="true" />
            )}
          </IconButton>
        )}
        {inMeeting && !readOnly && (
          <IconButton
            label={overlay.listening ? "Pause listening" : "Start listening"}
            onClick={toggleVoice}
          >
            {overlay.listening ? (
              <Mic size={16} strokeWidth={1.75} aria-hidden="true" />
            ) : (
              <MicOff size={16} strokeWidth={1.75} aria-hidden="true" />
            )}
          </IconButton>
        )}
        {inMeeting && !readOnly && (
          <IconButton label="Clear the session" onClick={clearSession} className="js-clear">
            <Trash2 size={16} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        {route !== "settings" && (
          <IconButton label="Settings" onClick={() => openSettings()}>
            <Settings size={16} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        {inMeeting && !readOnly && (
          <IconButton label="End meeting" onClick={() => void endMeeting()}>
            <LogOut size={16} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        {inMeeting && overlay.meeting?.folderAuto && (
          <IconButton label="Save as series" onClick={openSaveFolder}>
            <Folder size={16} strokeWidth={1.75} aria-hidden="true" />
          </IconButton>
        )}
        <IconButton label="Hide the overlay" onClick={closeWindow}>
          <X size={16} strokeWidth={1.75} aria-hidden="true" />
        </IconButton>
      </div>
    </header>
  );
}
