import {
  Camera,
  Check,
  Copy,
  Ear,
  Folder,
  LogIn,
  LogOut,
  Mic,
  MicOff,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  Wallet,
  WifiOff,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { copyToClipboard, invoke } from "../lib/bridge";
import { cn } from "../lib/cn";
import { prettyKeys } from "../lib/pretty";
import type {
  Card as CardData,
  CardKind,
  PermissionList,
  PermissionState,
  SignInInfo,
} from "../lib/types";
import {
  acceptNotice,
  cancelSignIn,
  dismissOverlay,
  isNotesMode,
  memoryNoticeAccept,
  openBuyPage,
  openPrivacy,
  openSettings,
  openUrl,
  quitApp,
  retry,
  startSignIn,
  toggleVoice,
  useOverlay,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { Hint } from "./Hint";
import { SignInPanel } from "./SignInPanel";

const CARD_META: Record<CardKind, { icon: typeof Mic; tone: "info" | "warning" | "idle" }> = {
  permissions: { icon: ShieldCheck, tone: "info" },
  "signed-out": { icon: LogIn, tone: "info" },
  notice: { icon: ShieldCheck, tone: "info" },
  "memory-notice": { icon: ShieldCheck, tone: "info" },
  "out-of-credits": { icon: Wallet, tone: "warning" },
  reconnecting: { icon: RefreshCw, tone: "info" },
  offline: { icon: WifiOff, tone: "warning" },
  microphone: { icon: MicOff, tone: "warning" },
  "screen-recording": { icon: Camera, tone: "warning" },
  "helper-missing": { icon: Folder, tone: "warning" },
  replaced: { icon: LogOut, tone: "warning" },
  "update-required": { icon: RefreshCw, tone: "warning" },
  problem: { icon: TriangleAlert, tone: "warning" },
  idle: { icon: Ear, tone: "idle" },
};

const TONE_STYLES: Record<string, string> = {
  info: "border-info/32 bg-info/8",
  warning: "border-warning/32 bg-warning/8",
  idle: "border-transparent bg-transparent p-0",
};

const ICON_STYLES: Record<string, string> = {
  info: "text-info",
  warning: "text-warning",
  idle: "text-muted-foreground",
};

/** A button that copies text and flashes "Copied". */
function CopyButton({
  label,
  text,
  variant = "primary",
}: {
  label: string;
  text: string;
  variant?: "primary" | "secondary";
}): React.ReactElement {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      variant={variant}
      className={cn(copied && "border-primary text-primary")}
      onClick={() => {
        void copyToClipboard(text).then((ok) => {
          if (!ok) return;
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1200);
        });
      }}
    >
      {copied ? "Copied" : label}
    </Button>
  );
}

function CardError({ message }: { message: string | null }): React.ReactElement | null {
  if (!message) return null;
  return <p className="mt-2 text-sm text-destructive">{message}</p>;
}

// ── Sign-in (in-overlay device login) ──────────────────────────────────────

function failureText(info: SignInInfo): string {
  if (info.phase === "denied") return "The sign-in was denied on the website. Try again.";
  if (info.phase === "expired") return "The code expired before it was approved. Try again.";
  if (info.phase === "cancelled") return "Sign-in cancelled.";
  return info.error || "Sign-in failed. Try again.";
}

function SignIn({
  info,
  onError,
}: {
  info: SignInInfo;
  onError: (message: string) => void;
}): React.ReactElement {
  const failed = ["denied", "expired", "cancelled", "error"].includes(info.phase);

  if (info.phase === "starting") {
    return (
      <div className="mt-2">
        <p className="text-sm text-muted-foreground">Requesting a sign-in code…</p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="secondary" onClick={cancelSignIn}>
            Cancel
          </Button>
        </div>
      </div>
    );
  }

  if (failed) {
    return (
      <div className="mt-2">
        <p className="text-sm text-destructive">{failureText(info)}</p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button variant="primary" onClick={startSignIn}>
            Try again
          </Button>
          <Button variant="secondary" onClick={cancelSignIn}>
            Dismiss
          </Button>
        </div>
      </div>
    );
  }

  const openUrlValue = info.verificationUriComplete || info.verificationUri;
  return (
    <div className="mt-2">
      <p className="text-sm text-muted-foreground">
        Enter this code on the FinalClues website:
      </p>
      <div className="mt-1 mb-2 inline-flex items-center gap-2 rounded-[10px] border border-border bg-muted px-2 py-1">
        <span className="font-mono text-xl font-bold tracking-[0.12em] select-text">
          {info.userCode}
        </span>
        <button
          type="button"
          aria-label="Copy the sign-in code"
          data-tooltip="Copy the sign-in code"
          className="inline-flex size-6 cursor-pointer items-center justify-center rounded-full text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
          onClick={() => {
            void copyToClipboard(info.userCode).then((ok) => {
              if (!ok) onError("Could not copy the code.");
            });
          }}
        >
          <Copy size={14} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="primary"
          disabled={!openUrlValue}
          onClick={() => {
            if (openUrlValue) openUrl(openUrlValue);
          }}
        >
          Open the sign-in page
        </Button>
        <Button variant="secondary" onClick={cancelSignIn}>
          Cancel
        </Button>
      </div>
      <p className="mt-2 text-sm text-muted-foreground">
        {info.phase === "slow-down" ? "Still waiting for approval…" : "Waiting for approval…"}
      </p>
    </div>
  );
}

// ── Permission checklist ───────────────────────────────────────────────────

const PERMISSIONS: {
  key: keyof PermissionList;
  id: string;
  icon: typeof Mic;
  name: string;
  why: string;
  pane: "microphone" | "screen";
}[] = [
  {
    key: "microphone",
    id: "microphone",
    icon: Mic,
    name: "Microphone",
    why: "Hears your side of the call.",
    pane: "microphone",
  },
  {
    key: "systemAudio",
    id: "system-audio",
    icon: Ear,
    name: "System audio",
    why: "Hears the other person. Play any sound, then test.",
    pane: "screen",
  },
  {
    key: "screen",
    id: "screen",
    icon: Camera,
    name: "Screen recording",
    why: "Reads questions on your screen. After allowing, run `fclues restart`.",
    pane: "screen",
  },
];

function PermissionsChecklist({
  onError,
}: {
  onError: (message: string) => void;
}): React.ReactElement {
  const [state, setState] = useState<Partial<Record<keyof PermissionList, PermissionState>>>({});
  const [owner, setOwner] = useState<string | null>(null);
  const [busy, setBusy] = useState("");
  const busyRef = useRef("");

  const check = (request: string | null) => {
    if (request) {
      setBusy(request);
      busyRef.current = request;
    }
    void invoke<PermissionList>("permissions_check", { request })
      .then((result) => {
        setOwner(result.permissionOwner);
        setState((previous) => ({
          ...previous,
          microphone: result.microphone,
          screen: result.screen,
          ...(request === "system-audio" ? { systemAudio: result.systemAudio } : {}),
        }));
      })
      .catch((error) => onError(`Could not check permissions: ${error}`))
      .finally(() => {
        if (request) {
          setBusy("");
          busyRef.current = "";
        }
      });
  };

  useEffect(() => {
    check(null);
    const timer = window.setInterval(() => {
      if (!busyRef.current) check(null);
    }, 2000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="mt-2">
      <p className="text-sm text-muted-foreground">
        {`macOS asks for these on behalf of ${owner || "your terminal app"}, the app you started FinalClues from.`}
      </p>
      <div className="flex flex-col">
        {PERMISSIONS.map((item) => {
          const value = state[item.key] ?? "unknown";
          const itemBusy = busy === item.id;
          const Icon = value === "granted" ? Check : item.icon;
          return (
            <div
              key={item.id}
              data-state={value}
              className="flex items-center gap-3 border-t border-border py-3"
            >
              <div
                className={cn(
                  "grid size-7 shrink-0 place-items-center rounded-full bg-muted",
                  value === "granted" && "bg-primary text-primary-foreground",
                  value === "denied" && "text-destructive",
                )}
              >
                <Icon size={14} strokeWidth={1.75} aria-hidden="true" />
              </div>
              <div className="min-w-0 flex-1">
                <p className="text-base font-semibold">{item.name}</p>
                <Hint
                  className="text-sm"
                  text={
                    value === "silent"
                      ? "No sound heard. Play something and test again, or check System Settings."
                      : item.why
                  }
                />
              </div>
              <div className="flex shrink-0 gap-2">
                {value === "granted" ? (
                  <p className="text-sm text-muted-foreground">Allowed</p>
                ) : (
                  <>
                    {(value === "denied" || value === "silent") && (
                      <Button
                        variant="secondary"
                        onClick={() => openPrivacy(item.pane)}
                      >
                        Open Settings
                      </Button>
                    )}
                    {(value !== "denied" || item.id === "screen") && (
                      <Button
                        variant="primary"
                        disabled={Boolean(busy)}
                        onClick={() => check(item.id)}
                      >
                        {item.id === "system-audio"
                          ? itemBusy
                            ? "Listening…"
                            : "Test"
                          : "Allow"}
                      </Button>
                    )}
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <Button variant="secondary" onClick={dismissOverlay}>
          Done
        </Button>
      </div>
    </div>
  );
}

// ── The card itself ────────────────────────────────────────────────────────

function CardActions({
  kind,
  onError,
}: {
  kind: CardKind;
  onError: (message: string) => void;
}): React.ReactElement | null {
  const row = "mt-2 flex flex-wrap items-center gap-2";
  switch (kind) {
    case "signed-out":
      return (
        <div className={row}>
          <Button variant="primary" onClick={startSignIn}>
            Sign in
          </Button>
          <Button variant="secondary" onClick={() => openSettings()}>
            Open settings
          </Button>
        </div>
      );
    case "notice":
      return (
        <div className={row}>
          <Button
            variant="primary"
            onClick={() => {
              void acceptNotice().catch((error) =>
                onError(`Could not accept the notice: ${error}`),
              );
            }}
          >
            Accept notice
          </Button>
          <Button variant="secondary" onClick={() => openSettings("notice")}>
            Read in settings
          </Button>
        </div>
      );
    case "memory-notice":
      return (
        <div className={row}>
          <Button
            variant="primary"
            onClick={() => {
              void memoryNoticeAccept().catch((error) =>
                onError(`Could not save the acknowledgement: ${error}`),
              );
            }}
          >
            I understand
          </Button>
        </div>
      );
    case "out-of-credits":
      return (
        <div className={row}>
          <Button
            variant="primary"
            onClick={() => {
              try {
                openBuyPage();
              } catch (error) {
                onError(`Could not open the account page: ${error}`);
              }
            }}
          >
            Add credits
          </Button>
          <Button variant="secondary" onClick={retry}>
            Retry
          </Button>
        </div>
      );
    case "reconnecting":
    case "offline":
      return (
        <div className={row}>
          <Button variant="primary" onClick={retry}>
            Retry now
          </Button>
        </div>
      );
    case "microphone":
      return (
        <div className={row}>
          <Button variant="primary" onClick={() => openPrivacy("microphone")}>
            Open System Settings
          </Button>
          <Button variant="secondary" onClick={toggleVoice}>
            Retry
          </Button>
        </div>
      );
    case "screen-recording":
      return (
        <div className={row}>
          <Button variant="primary" onClick={() => openPrivacy("screen")}>
            Open System Settings
          </Button>
          <Button variant="secondary" onClick={dismissOverlay}>
            Dismiss
          </Button>
        </div>
      );
    case "helper-missing":
      return (
        <div className={row}>
          <CopyButton label="Copy build command" text="native/macos-audio-tap/build.sh" />
          <Button variant="secondary" onClick={toggleVoice}>
            Retry
          </Button>
        </div>
      );
    case "replaced":
      return (
        <div className={row}>
          <Button variant="primary" onClick={quitApp}>
            Quit FinalClues
          </Button>
          <Button variant="secondary" onClick={dismissOverlay}>
            Dismiss
          </Button>
        </div>
      );
    case "update-required":
      return (
        <div className={row}>
          <CopyButton label="Copy `fclues update`" text="fclues update" />
          <Button variant="secondary" onClick={dismissOverlay}>
            Hide
          </Button>
        </div>
      );
    case "problem":
      return (
        <div className={row}>
          <Button variant="primary" onClick={retry}>
            Retry
          </Button>
          <Button variant="secondary" onClick={dismissOverlay}>
            Dismiss
          </Button>
        </div>
      );
    case "idle":
    case "permissions":
    default:
      return null;
  }
}

function EdgeCard({ card }: { card: CardData }): React.ReactElement {
  const [error, setError] = useState<string | null>(null);
  const state = useOverlay((s) => s);
  const meta = CARD_META[card.kind] ?? CARD_META.problem;
  const Icon = meta.icon;
  const stealthHint =
    state.overlay.stealth &&
    card.kind !== "idle" &&
    state.route === "meeting" &&
    !state.meetingReadOnly;

  return (
    <div
      data-tone={meta.tone}
      data-kind={card.kind}
      className={cn(
        "card flex items-start gap-2 rounded-[12px] border border-border bg-muted/65 p-4 text-sm",
        TONE_STYLES[meta.tone],
      )}
    >
      {card.kind !== "permissions" && (
        <div
          className={cn(
            "inline-flex size-5 shrink-0 items-center justify-center rounded-sm bg-muted/65 text-muted-foreground",
            ICON_STYLES[meta.tone],
          )}
        >
          <Icon size={14} strokeWidth={1.75} aria-hidden="true" />
        </div>
      )}
      <div className="min-w-0 flex-1">
        <p className="text-base font-medium text-foreground">{card.message}</p>
        {card.hint && <Hint className="mt-1" text={card.hint} />}
        {card.kind === "permissions" ? (
          <PermissionsChecklist onError={setError} />
        ) : card.kind === "signed-out" && state.overlay.signIn ? (
          <SignIn info={state.overlay.signIn} onError={setError} />
        ) : (
          <CardActions kind={card.kind} onError={setError} />
        )}
        {stealthHint && (
          <p className="mt-1 text-sm text-muted-foreground">
            {prettyKeys(
              "Stealth mode: Ctrl+Alt+Enter presses the main button, Ctrl+Alt+Escape closes.",
            )}
          </p>
        )}
        <CardError message={error} />
      </div>
    </div>
  );
}

/** The edge-state cards (sign in, notice, credits, connection, permissions). */
export function Cards(): React.ReactElement {
  const state = useOverlay((s) => s);
  const card = state.overlay.card;
  if (!card) return <div id="cards" aria-live="polite" />;
  if (card.kind === "signed-out") {
    return (
      <div id="cards" aria-live="polite" className="flex shrink-0 flex-col gap-2 py-2">
        <SignInPanel info={state.overlay.signIn} />
      </div>
    );
  }
  if (card.kind === "idle") {
    const hasContent =
      state.heard.length > 0 ||
      state.say.live ||
      state.say.final.trim().length > 0 ||
      (["design", "code", "notes"] as const).some(
        (name) => (state.tabs[name].streamed || state.tabs[name].content).trim().length > 0,
      );
    if (state.route !== "meeting" || hasContent || isNotesMode(state)) {
      return <div id="cards" aria-live="polite" />;
    }
  }
  return (
    <div id="cards" aria-live="polite" className="flex shrink-0 flex-col gap-2">
      <EdgeCard card={card} />
    </div>
  );
}
