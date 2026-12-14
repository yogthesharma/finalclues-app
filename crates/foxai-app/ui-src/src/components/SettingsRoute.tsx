import {
  AlignLeft,
  Eye,
  Keyboard,
  List,
  Mic,
  Monitor,
  Moon,
  ShieldCheck,
  Sun,
  User,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";

import { cn } from "../lib/cn";
import {
  formatCredits,
  formatShortDate,
  minutesLeftLabel,
} from "../lib/format";
import { Markdown } from "../lib/markdown";
import { setThemeChoice, useThemeChoice, type ThemeChoice } from "../lib/theme";
import { playCue, setSoundsEnabled, useSoundsEnabled } from "../lib/sounds";
import type { PermissionState } from "../lib/types";
import {
  loadProjectStatus,
  openBuyPage,
  openPrivacy,
  openUrl,
  shareStop,
  useOverlay,
  useProjectStatus,
  workspaceChange,
} from "../state/overlay";
import {
  acceptNotice,
  cancelSignIn,
  checkPermissions,
  configValue,
  languageLabel,
  loadSettings,
  modeName,
  saveKey,
  setActiveSection,
  setFolderMemory,
  settingsStore,
  signOut,
  startSignIn,
  useSettings,
  type SettingsState,
} from "../state/settings";
import { Button } from "./ui/Button";
import { Input } from "./ui/Input";
import { Select } from "./ui/Select";
import { Switch } from "./ui/Switch";

export interface SettingsSectionDef {
  id: string;
  label: string;
  icon: ReactNode;
}

/** The Settings sections, in the order the drill-in sidebar shows them. */
export const SETTINGS_SECTIONS: SettingsSectionDef[] = [
  {
    id: "meeting",
    label: "Meeting",
    icon: <Mic size={18} strokeWidth={1.75} />,
  },
  {
    id: "about",
    label: "About you",
    icon: <User size={18} strokeWidth={1.75} />,
  },
  {
    id: "overlay",
    label: "Overlay",
    icon: <Eye size={18} strokeWidth={1.75} />,
  },
  {
    id: "shortcuts",
    label: "Shortcuts",
    icon: <Keyboard size={18} strokeWidth={1.75} />,
  },
  {
    id: "permissions",
    label: "Permissions",
    icon: <ShieldCheck size={18} strokeWidth={1.75} />,
  },
  {
    id: "privacy",
    label: "Privacy",
    icon: <ShieldCheck size={18} strokeWidth={1.75} />,
  },
  {
    id: "account",
    label: "Account",
    icon: <User size={18} strokeWidth={1.75} />,
  },
];

/**
 * The rows inside each Settings section, as the drill-in sidebar lists them.
 * Selecting one scrolls the form to that field.
 */
export const SETTINGS_FIELDS: Record<string, { id: string; label: string }[]> =
  {
    meeting: [
      { id: "meeting.folder_mode", label: "Series meeting mode" },
      { id: "meeting.quick_mode", label: "Quick meeting mode" },
      { id: "voice.programming_language", label: "Answer language" },
      { id: "voice.answer_style", label: "Answer style" },
      { id: "voice.capture_mic", label: "Capture my microphone" },
      { id: "voice.auto_screenshot", label: "Automatic screenshots" },
      { id: "ui.detect_calls", label: "Detect calls and ask me" },
      { id: "ui.suggest_folders", label: "Suggest series" },
      { id: "voice.stt_keyterms", label: "Words to recognise" },
      { id: "folders.memory", label: "Remember a series' meetings" },
    ],
    about: [
      { id: "profile.resume_path", label: "Résumé file" },
      { id: "profile.profile_path", label: "Profile file" },
      { id: "project.workspace_dir", label: "Project folder" },
    ],
    overlay: [
      { id: "ui.opacity", label: "Panel opacity" },
      { id: "ui.click_through", label: "Stealth mode" },
      { id: "ui.theme", label: "Theme" },
    ],
    shortcuts: [{ id: "shortcuts", label: "Keyboard shortcuts" }],
    permissions: [
      { id: "permissions.microphone", label: "Microphone" },
      { id: "permissions.systemAudio", label: "System audio" },
      { id: "permissions.screen", label: "Screen recording" },
    ],
    privacy: [
      { id: "telemetry.crash_reports", label: "Send crash reports" },
      { id: "telemetry.usage_analytics", label: "Send usage analytics" },
    ],
    account: [
      { id: "account.summary", label: "Email & credits" },
      { id: "account.notice", label: "Privacy & usage notice" },
    ],
  };

const SECTION_META: Record<string, { title: string; hint: string }> = {
  meeting: {
    title: "Meeting",
    hint: "How FinalClues listens and what the answers assume.",
  },
  about: {
    title: "About you",
    hint: "Files FinalClues may use to personalise answers.",
  },
  overlay: {
    title: "Overlay",
    hint: "How the panel looks and behaves over other apps.",
  },
  shortcuts: {
    title: "Shortcuts",
    hint: "Global accelerators. Combine modifiers with a key, for example Ctrl+Alt+R.",
  },
  permissions: {
    title: "Permissions",
    hint: "macOS asks the app you started FinalClues from. You can change each later in System Settings.",
  },
  privacy: {
    title: "Privacy",
    hint: "What FinalClues sends to help fix crashes and improve the product. No meeting content is ever included.",
  },
  account: { title: "Account", hint: "" },
};

/**
 * A draft string that follows the config value: it starts empty (the config is
 * still loading) and resets whenever the stored value changes.
 */
function useDraft(value: string): [string, (next: string) => void] {
  const [draft, setDraft] = useState(value);
  const last = useRef(value);
  useEffect(() => {
    if (last.current !== value) {
      last.current = value;
      setDraft(value);
    }
  }, [value]);
  return [draft, setDraft];
}

function SectionCard({
  id,
  children,
}: {
  id: string;
  children: ReactNode;
}): React.ReactElement {
  const meta = SECTION_META[id];
  return (
    <section
      id={`settings-section-${id}`}
      aria-labelledby={`settings-title-${id}`}
      className="flex flex-col gap-2"
    >
      <h2
        id={`settings-title-${id}`}
        className="border-b border-border pb-1 text-sm font-medium tracking-[0.06em] text-muted-foreground uppercase"
      >
        {meta.title}
      </h2>
      {meta.hint && (
        <p className="text-xs text-muted-foreground">{meta.hint}</p>
      )}
      <div className="flex flex-col">{children}</div>
    </section>
  );
}

function Field({
  label,
  help,
  children,
  htmlFor,
  anchor,
}: {
  label: string;
  help?: string;
  children: ReactNode;
  htmlFor?: string;
  /** Scroll anchor id, so the sidebar can jump to this field. */
  anchor?: string;
}): React.ReactElement {
  return (
    <div
      id={anchor ? `settings-field-${anchor}` : undefined}
      className="flex flex-col gap-2 border-b border-border py-3 last:border-b-0"
    >
      <div className="flex min-h-11 flex-wrap items-center gap-2">
        {htmlFor ? (
          <label
            htmlFor={htmlFor}
            className="flex-[1_0_100%] text-base font-medium"
          >
            {label}
          </label>
        ) : (
          <span className="flex-[1_0_100%] text-base font-medium">{label}</span>
        )}
        {children}
      </div>
      {help && (
        <p className="text-xs leading-relaxed text-muted-foreground">{help}</p>
      )}
    </div>
  );
}

function ToggleField({
  state,
  keyName,
  label,
  help,
}: {
  state: SettingsState;
  keyName: string;
  label: string;
  help: string;
}): React.ReactElement {
  const checked = configValue(state, keyName) === "true";
  return (
    <Field label={label} help={help} anchor={keyName}>
      <Switch
        label={label}
        checked={checked}
        onCheckedChange={(next) => {
          void saveKey(keyName, next ? "true" : "false").catch(() => {});
        }}
      />
    </Field>
  );
}

function SelectField({
  state,
  keyName,
  label,
  help,
  values,
  labels,
}: {
  state: SettingsState;
  keyName: string;
  label: string;
  help: string;
  values: string[];
  labels?: (value: string) => string;
}): React.ReactElement {
  const id = `settings-input-${keyName.replace(/\./g, "-")}`;
  return (
    <Field label={label} help={help} htmlFor={id} anchor={keyName}>
      <Select
        id={id}
        value={configValue(state, keyName)}
        options={values.map((value) => ({
          value,
          label: labels ? labels(value) : value,
        }))}
        onChange={(event) => {
          void saveKey(keyName, event.target.value).catch(() => {});
        }}
      />
    </Field>
  );
}

function DraftField({
  state,
  keyName,
  label,
  help,
  placeholder,
}: {
  state: SettingsState;
  keyName: string;
  label: string;
  help: string;
  placeholder?: string;
}): React.ReactElement {
  const id = `settings-input-${keyName.replace(/\./g, "-")}`;
  const [value, setValue] = useDraft(configValue(state, keyName));
  const save = () => void saveKey(keyName, value).catch(() => {});
  return (
    <Field label={label} help={help} htmlFor={id} anchor={keyName}>
      <Input
        id={id}
        value={value}
        placeholder={placeholder}
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            save();
          }
        }}
      />
      <Button variant="secondary" onClick={save}>
        Save
      </Button>
    </Field>
  );
}

function SliderField({
  state,
  keyName,
  label,
  help,
}: {
  state: SettingsState;
  keyName: string;
  label: string;
  help: string;
}): React.ReactElement {
  const [value, setValue] = useDraft(
    String(Number(configValue(state, keyName) || 0.95)),
  );
  const save = () => void saveKey(keyName, value).catch(() => {});
  return (
    <Field label={label} help={help} anchor={keyName}>
      <input
        type="range"
        aria-label={label}
        min={0.1}
        max={1}
        step={0.05}
        value={Number(value)}
        onChange={(event) => {
          const alpha = Number(event.target.value);
          setValue(String(alpha));
          document.documentElement.style.setProperty(
            "--panel-alpha",
            `${alpha * 100}%`,
          );
        }}
        onPointerUp={save}
        onKeyUp={save}
        className="field-slider h-8 min-w-0 flex-1"
      />
      <span className="min-w-[42px] text-right text-sm text-muted-foreground tabular-nums">
        {Math.round(Number(value) * 100)}%
      </span>
    </Field>
  );
}

function ChoiceField({
  state,
  keyName,
  label,
  help,
  options,
}: {
  state: SettingsState;
  keyName: string;
  label: string;
  help: string;
  options: { value: string; label: string; icon: ReactNode }[];
}): React.ReactElement {
  const current = configValue(state, keyName) || options[0]?.value;
  return (
    <Field label={label} help={help} anchor={keyName}>
      <div
        role="radiogroup"
        aria-label={label}
        className="flex flex-wrap gap-2"
      >
        {options.map((option) => {
          const active = current === option.value;
          return (
            <Button
              key={option.value}
              role="radio"
              aria-checked={active}
              variant={active ? "lime" : "secondary"}
              size="sm"
              className="gap-1.5"
              onClick={() => {
                if (!active)
                  void saveKey(keyName, option.value).catch(() => {});
              }}
            >
              {option.icon}
              {option.label}
            </Button>
          );
        })}
      </div>
    </Field>
  );
}

function FolderMemory({
  state,
  onError,
}: {
  state: SettingsState;
  onError: (message: string) => void;
}): React.ReactElement {
  if (!state.folders.length) {
    return (
      <p className="py-3 text-xs text-muted-foreground">
        Create a series on the Series page to choose whether its meetings are
        remembered.
      </p>
    );
  }
  return (
    <div className="flex flex-col">
      {state.folders.map((folder) => (
        <div
          key={folder.id}
          className="flex min-h-11 items-center gap-2 border-b border-border py-2 last:border-b-0"
        >
          <span className="flex-1 text-base font-medium">
            {folder.name || "Series"}
          </span>
          <Switch
            label={`Remember meetings in ${folder.name || "this series"}`}
            checked={folder.memory !== false}
            onCheckedChange={(next) => {
              void setFolderMemory(folder.id, next).catch((error) =>
                onError(String(error)),
              );
            }}
          />
        </div>
      ))}
    </div>
  );
}

const PERMISSIONS: {
  key: keyof SettingsState["permissions"];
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
    icon: Mic,
    name: "System audio",
    why: "Hears the other person. Play any sound, then test.",
    pane: "screen",
  },
  {
    key: "screen",
    id: "screen",
    icon: Monitor,
    name: "Screen recording",
    why: "Reads questions on your screen. After allowing, run `fclues restart`.",
    pane: "screen",
  },
];

function PermissionsSection({
  state,
}: {
  state: SettingsState;
}): React.ReactElement {
  return (
    <div className="flex flex-col">
      <p className="text-sm text-muted-foreground">
        {`macOS asks for these on behalf of ${state.permissionOwner || "your terminal app"}, the app you started FinalClues from.`}
      </p>
      {PERMISSIONS.map((item) => {
        const value: PermissionState = state.permissions[item.key] ?? "unknown";
        const busy = state.permissionBusy === item.id;
        const Icon = item.icon;
        return (
          <div
            key={item.id}
            id={`settings-field-permissions.${item.key}`}
            data-state={value}
            className="flex items-center gap-3 border-b border-border py-3 last:border-b-0"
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
              <p className="text-sm text-muted-foreground">
                {value === "silent"
                  ? "No sound heard. Play something and test again, or check System Settings."
                  : item.why}
              </p>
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
                      disabled={Boolean(state.permissionBusy)}
                      onClick={() => void checkPermissions(item.id)}
                    >
                      {item.id === "system-audio"
                        ? busy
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
  );
}

function SoundsField(): React.ReactElement {
  const enabled = useSoundsEnabled();
  return (
    <Field
      label="Meeting sounds"
      help="A soft chime when a meeting starts and ends. Plays on this Mac only."
      anchor="ui.sounds"
    >
      <Switch
        label="Play meeting sounds"
        checked={enabled}
        onCheckedChange={(next) => {
          setSoundsEnabled(next);
          if (next) playCue("start");
        }}
      />
    </Field>
  );
}

const THEME_OPTIONS: { value: ThemeChoice; label: string; icon: typeof Sun }[] =
  [
    { value: "light", label: "Light", icon: Sun },
    { value: "dark", label: "Dark", icon: Moon },
    { value: "system", label: "System", icon: Monitor },
  ];

function ThemeField(): React.ReactElement {
  const theme = useThemeChoice();
  return (
    <Field
      label="Theme"
      help="Light is the default. System follows macOS."
      anchor="ui.theme"
    >
      <div
        role="radiogroup"
        aria-label="Theme"
        className="flex flex-wrap gap-2"
      >
        {THEME_OPTIONS.map((option) => {
          const active = theme === option.value;
          const Icon = option.icon;
          return (
            <Button
              key={option.value}
              role="radio"
              aria-checked={active}
              variant={active ? "lime" : "secondary"}
              size="sm"
              className="gap-1.5"
              onClick={() => setThemeChoice(option.value)}
            >
              <Icon size={14} strokeWidth={1.75} aria-hidden="true" />
              {option.label}
            </Button>
          );
        })}
      </div>
    </Field>
  );
}

function CreditsSummary({
  state,
}: {
  state: SettingsState;
}): React.ReactElement {
  const { credits, account } = state;
  if (!credits || credits.creditsTotal === undefined) {
    return (
      <div className="flex justify-between gap-2 text-sm">
        <span className="text-muted-foreground">Credits</span>
        <span className="font-semibold break-words">
          {account?.balance || "—"}
        </span>
      </div>
    );
  }
  const unlimited = credits.creditsUnlimited === true;
  const assist = minutesLeftLabel(credits.minsLeftAssist);
  const notes = minutesLeftLabel(credits.minsLeftNotes);
  const reset = formatShortDate(credits.planPeriodEnd);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex justify-between gap-2 text-sm">
        <span className="text-muted-foreground">Credits</span>
        <span className="font-semibold">
          {unlimited
            ? "unlimited"
            : `${formatCredits(credits.creditsTotal ?? 0)} credits`}
        </span>
      </div>
      {!unlimited && (
        <>
          <div className="flex justify-between gap-2 text-sm">
            <span className="text-muted-foreground">
              {credits.planName ? `${credits.planName} plan` : "Plan credits"}
            </span>
            <span className="font-semibold">
              {formatCredits(credits.creditsPlan ?? 0)}
              {reset ? ` · resets ${reset}` : ""}
            </span>
          </div>
          <div className="flex justify-between gap-2 text-sm">
            <span className="text-muted-foreground">Pack credits</span>
            <span className="font-semibold">
              {formatCredits(credits.creditsPack ?? 0)}
            </span>
          </div>
        </>
      )}
      {(assist || notes) && (
        <p className="text-xs text-muted-foreground">
          {[assist && `Assist ${assist}`, notes && `Notes ${notes}`]
            .filter(Boolean)
            .join(" · ")}
        </p>
      )}
    </div>
  );
}

function AccountSection({
  state,
}: {
  state: SettingsState;
}): React.ReactElement {
  const { account, notice, signIn } = state;
  return (
    <div className="flex flex-col gap-3">
      <div
        id="settings-field-account.summary"
        className="flex flex-col gap-2 rounded-[12px] border border-border bg-card p-4"
      >
        {!account || !account.loggedIn ? (
          signIn.active ? (
            <>
              <p className="text-sm text-muted-foreground">
                {signIn.status || "Waiting for approval…"}
              </p>
              {signIn.code?.userCode && (
                <p className="text-xl font-bold tracking-[0.14em] tabular-nums select-text">
                  {signIn.code.userCode}
                </p>
              )}
              {signIn.failed && (
                <p role="alert" className="text-xs text-destructive">
                  {signIn.failed}
                </p>
              )}
              <div className="flex flex-wrap gap-2">
                {signIn.code?.verificationUriComplete && (
                  <Button
                    variant="primary"
                    onClick={() =>
                      openUrl(signIn.code!.verificationUriComplete)
                    }
                  >
                    Open the sign-in page
                  </Button>
                )}
                <Button variant="secondary" onClick={cancelSignIn}>
                  Cancel
                </Button>
              </div>
            </>
          ) : (
            <>
              <p className="text-sm text-muted-foreground">
                You are not signed in. Sign in here or run{" "}
                <code>fclues login</code> in a terminal.
              </p>
              <div className="flex flex-wrap gap-2">
                <Button variant="primary" onClick={startSignIn}>
                  Sign in
                </Button>
              </div>
            </>
          )
        ) : (
          <>
            <div className="flex justify-between gap-2 text-sm">
              <span className="text-muted-foreground">Email</span>
              <span className="font-semibold break-words">
                {account.email || "—"}
              </span>
            </div>
            <CreditsSummary state={state} />
            <div className="flex flex-wrap gap-2">
              <Button
                variant="primary"
                disabled={!account.buyUrl}
                title={
                  account.buyUrl
                    ? undefined
                    : "Set account.site_url to add credits"
                }
                onClick={openBuyPage}
              >
                Add credits
              </Button>
              <Button variant="danger" onClick={signOut}>
                Sign out
              </Button>
            </div>
          </>
        )}
      </div>

      <div
        id="settings-field-account.notice"
        className="flex flex-col gap-2 rounded-[12px] border border-border bg-card p-4"
      >
        <h3 className="flex items-center gap-1 font-heading text-base font-medium">
          <ShieldCheck size={14} strokeWidth={1.75} aria-hidden="true" />
          Privacy &amp; usage notice
        </h3>
        <div className="notice-content max-h-40 overflow-y-auto rounded-[10px] border border-border bg-muted p-3 text-sm leading-relaxed">
          {!notice ? (
            "Loading…"
          ) : notice.markdown && notice.markdown.trim() ? (
            <Markdown text={notice.markdown} />
          ) : notice.url ? (
            `Could not download the notice text. Read it at ${notice.url}`
          ) : (
            "No notice available."
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            variant="primary"
            disabled={!notice || typeof notice.version !== "number"}
            onClick={acceptNotice}
          >
            Accept
          </Button>
          {notice?.url && (
            <Button variant="secondary" onClick={() => openUrl(notice.url)}>
              Open the notice page
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

function ShortcutField({
  entry,
}: {
  entry: {
    key: string;
    action: string;
    accelerator: string;
    description: string;
  };
}): React.ReactElement {
  const id = `settings-input-${entry.key.replace(/\./g, "-")}`;
  const [value, setValue] = useDraft(entry.accelerator ?? "");
  const label = entry.action
    .replace(/_/g, " ")
    .replace(/^\w/, (c) => c.toUpperCase());
  return (
    <Field
      label={label}
      help={entry.description}
      htmlFor={id}
      anchor={entry.key}
    >
      <Input
        id={id}
        value={value}
        placeholder="Not set"
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            (event.target as HTMLInputElement).blur();
          }
        }}
        onBlur={() => {
          if (value === entry.accelerator) return;
          void saveKey(entry.key, value).catch(() => {});
        }}
      />
    </Field>
  );
}

/**
 * The "Shared folder" row: the folder currently shared (manual, Series or
 * detected), with Change and Stop sharing. The manual field below stays for
 * `fclues config` parity.
 */
function ProjectFolderField(): React.ReactElement {
  const { status, loaded } = useProjectStatus();

  useEffect(() => {
    loadProjectStatus();
  }, []);

  const active = Boolean(status?.active);
  const sourceLabel =
    status?.source === "series"
      ? "from this Series"
      : status?.source === "detected"
        ? "detected"
        : status?.source === "manual"
          ? "set here"
          : "";
  const change = (): void => {
    void workspaceChange().then(() => loadProjectStatus());
  };
  const stop = (): void => {
    void shareStop().then(() => loadProjectStatus());
  };

  return (
    <Field
      label="Shared folder"
      help={
        active
          ? "The folder currently shared with FinalClues. Change it or stop sharing."
          : "Nothing is shared right now. Choose a folder or set one manually below."
      }
    >
      <div className="flex flex-wrap items-center gap-2">
        {active ? (
          <>
            <span
              className="max-w-[16rem] truncate font-mono text-xs text-muted-foreground"
              data-tooltip={status?.path}
            >
              {status?.path}
            </span>
            {sourceLabel && (
              <span className="text-xs text-muted-foreground/80">
                ({sourceLabel})
              </span>
            )}
            <Button variant="secondary" size="sm" onClick={change}>
              Change…
            </Button>
            <Button variant="secondary" size="sm" onClick={stop}>
              Stop sharing
            </Button>
          </>
        ) : (
          <>
            <span className="text-xs text-muted-foreground">
              {loaded ? "Not sharing" : "Checking…"}
            </span>
            <Button variant="secondary" size="sm" onClick={change}>
              Choose folder…
            </Button>
          </>
        )}
      </div>
    </Field>
  );
}

/** The settings route: a sidebar of sections and their content cards. */
export function SettingsRoute(): React.ReactElement {
  const state = useSettings((s) => s);
  const currentSection = useOverlay((s) => s.currentSection);
  const reveal = useOverlay((s) => s.reveal);
  const [error, setError] = useState<string | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    loadSettings();
    const timer = window.setInterval(() => {
      if (!settingsStore.peek().permissionBusy) void checkPermissions(null);
    }, 3000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    if (!currentSection) return;
    const mapped =
      currentSection === "notice" || currentSection === "account"
        ? "account"
        : currentSection;
    setActiveSection(mapped);
  }, [currentSection, reveal?.nonce]);

  useEffect(() => {
    rootRef.current
      ?.querySelector(`#settings-section-${state.activeSection}`)
      ?.scrollIntoView({ block: "start" });
  }, [state.activeSection, reveal?.nonce]);

  const languages = state.options.languages?.length
    ? state.options.languages
    : ["python", "cpp", "java", "javascript", "typescript", "rust", "c"];

  return (
    <section aria-label="Settings" className="shell-page flex flex-col gap-4">
      <div ref={rootRef} className="flex min-w-0 flex-col gap-4">
        <div className="flex flex-col gap-1">
          <h1 className="font-heading text-xl leading-tight font-medium">
            Settings
          </h1>
          <p className="text-sm text-muted-foreground">
            Everything here is stored in your local configuration file.
          </p>
        </div>

        {state.activeSection === "meeting" && (
          <SectionCard id="meeting">
            <SelectField
              state={state}
              keyName="meeting.folder_mode"
              label="Default mode for Series meetings"
              help="Notes transcribes only; Assist answers live. Switch any meeting with the mode shortcut (see Shortcuts)."
              values={["notes", "assist"]}
              labels={modeName}
            />
            <SelectField
              state={state}
              keyName="meeting.quick_mode"
              label="Default mode for Quick meetings"
              help="Quick meetings start in Assist unless you change this."
              values={["notes", "assist"]}
              labels={modeName}
            />
            <SelectField
              state={state}
              keyName="voice.programming_language"
              label="Answer language"
              help="Language used for code samples and technical answers."
              values={languages}
              labels={languageLabel}
            />
            <ChoiceField
              state={state}
              keyName="voice.answer_style"
              label="Answer style"
              help="How the suggested answer is shown during a call."
              options={[
                {
                  value: "bullets",
                  label: "Bullet points",
                  icon: (
                    <List size={14} strokeWidth={1.75} aria-hidden="true" />
                  ),
                },
                {
                  value: "paragraph",
                  label: "Paragraph",
                  icon: (
                    <AlignLeft
                      size={14}
                      strokeWidth={1.75}
                      aria-hidden="true"
                    />
                  ),
                },
              ]}
            />
            <ToggleField
              state={state}
              keyName="voice.capture_mic"
              label="Capture my microphone"
              help="Include your own voice alongside the call audio."
            />
            <ToggleField
              state={state}
              keyName="voice.auto_screenshot"
              label="Automatic screenshots"
              help="Let FinalClues look at your screen when a question refers to it."
            />
            <ToggleField
              state={state}
              keyName="ui.detect_calls"
              label="Detect calls and ask me"
              help="Offer to start a meeting when Zoom, Teams, Meet or another call is active. The app never records automatically."
            />
            <ToggleField
              state={state}
              keyName="ui.suggest_folders"
              label="Suggest series"
              help="When a call starts, offer the series you last used for that app first."
            />
            <DraftField
              state={state}
              keyName="voice.stt_keyterms"
              label="Words to recognise"
              help="Names, products or jargon, separated by commas."
            />
            <div
              id="settings-field-folders.memory"
              className="flex flex-col gap-2 border-b border-border py-3 last:border-b-0"
            >
              <p className="text-xs leading-relaxed text-muted-foreground">
                Remember this series' meetings: transcripts, answers and
                summaries are stored in your account.
              </p>
              <FolderMemory state={state} onError={setError} />
            </div>
          </SectionCard>
        )}

        {state.activeSection === "about" && (
          <SectionCard id="about">
            <DraftField
              state={state}
              keyName="profile.resume_path"
              label="Résumé file"
              help="Full path to a PDF, Markdown or text file, attached when relevant."
              placeholder="/Users/you/Documents/resume.pdf"
            />
            <DraftField
              state={state}
              keyName="profile.profile_path"
              label="Profile file"
              help="Full path to a short bio or notes about you."
              placeholder="/Users/you/Documents/profile.md"
            />
            <ProjectFolderField />
            <DraftField
              state={state}
              keyName="project.workspace_dir"
              label="Project folder"
              help="Folder shared for code answers. Leave empty to turn project mode off."
              placeholder="/Users/you/Code/project"
            />
          </SectionCard>
        )}

        {state.activeSection === "overlay" && (
          <SectionCard id="overlay">
            <SliderField
              state={state}
              keyName="ui.opacity"
              label="Panel opacity"
              help="Lower values are more see-through over the app behind the panel."
            />
            <ToggleField
              state={state}
              keyName="ui.click_through"
              label="Stealth mode"
              help="Clicks pass through the panel; use the shortcuts to drive it."
            />
            <ThemeField />
            <SoundsField />
          </SectionCard>
        )}

        {state.activeSection === "shortcuts" && (
          <SectionCard id="shortcuts">
            {state.options.shortcuts?.length ? (
              state.options.shortcuts.map((entry) => (
                <ShortcutField key={entry.key} entry={entry} />
              ))
            ) : (
              <p className="py-3 text-xs text-muted-foreground">
                No shortcuts are configured.
              </p>
            )}
          </SectionCard>
        )}

        {state.activeSection === "permissions" && (
          <SectionCard id="permissions">
            <PermissionsSection state={state} />
          </SectionCard>
        )}

        {state.activeSection === "privacy" && (
          <SectionCard id="privacy">
            <ToggleField
              state={state}
              keyName="telemetry.crash_reports"
              label="Send crash reports"
              help="Send crash reports — no meeting content is ever included"
            />
            <ToggleField
              state={state}
              keyName="telemetry.usage_analytics"
              label="Send usage analytics"
              help="Send usage analytics — counts and timings only"
            />
            <div className="py-3">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => openUrl("https://finalclues.com/privacy")}
              >
                Read the privacy policy
              </Button>
            </div>
          </SectionCard>
        )}

        {state.activeSection === "account" && (
          <SectionCard id="account">
            <AccountSection state={state} />
          </SectionCard>
        )}

        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}

        <div className="sticky bottom-0 border-t border-border bg-background/92 pt-2">
          <p
            className={cn(
              "min-h-4 text-sm",
              state.status.ok === true && "text-success-foreground",
              state.status.ok === false && "text-destructive",
              state.status.ok === null && "text-muted-foreground",
            )}
          >
            {state.status.text}
          </p>
        </div>
      </div>
    </section>
  );
}
