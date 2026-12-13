import { invoke, listen } from "../lib/bridge";
import type {
  AccountStatus,
  ConfigEntry,
  Folder,
  MeetingsView,
  ModeRates,
  NoticeView,
  PermissionList,
  PermissionState,
  SettingsOptions,
  SignInCode,
  SignInResult,
} from "../lib/types";
import { createStore, useStore } from "./store";

/** Internal keys the settings view never renders. */
const INTERNAL_KEYS = new Set([
  "account.api_base_url",
  "account.realtime_url",
  "account.download_url",
  "account.device_id",
  "account.email",
  "account.site_url",
  "notice.accepted_version",
  "memory.acknowledged",
]);
const INTERNAL_PREFIXES = ["notice."];

export function visibleKey(key: string): boolean {
  if (INTERNAL_KEYS.has(key)) return false;
  return !INTERNAL_PREFIXES.some((prefix) => key.startsWith(prefix));
}

export interface SignInState {
  active: boolean;
  code: SignInCode | null;
  status: string;
  failed: string;
}

export interface SettingsState {
  options: SettingsOptions;
  config: Record<string, ConfigEntry>;
  account: AccountStatus | null;
  credits: ModeRates | null;
  notice: NoticeView | null;
  signIn: SignInState;
  permissions: Partial<Record<keyof PermissionList, PermissionState>>;
  permissionOwner: string | null;
  permissionBusy: string;
  status: { text: string; ok: boolean | null };
  activeSection: string;
  folders: Folder[];
}

export const settingsStore = createStore<SettingsState>({
  options: { languages: [], shortcuts: [] },
  config: {},
  account: null,
  credits: null,
  notice: null,
  signIn: { active: false, code: null, status: "", failed: "" },
  permissions: {},
  permissionOwner: null,
  permissionBusy: "",
  status: { text: "", ok: null },
  activeSection: "meeting",
  folders: [],
});

export function useSettings<S>(selector: (state: SettingsState) => S): S {
  return useStore(settingsStore, selector);
}

function set(updater: (state: SettingsState) => SettingsState): void {
  settingsStore.set(updater);
}

export function setStatus(text: string, ok: boolean | null = null): void {
  set((state) => ({ ...state, status: { text, ok } }));
}

export function setActiveSection(section: string): void {
  set((state) => ({ ...state, activeSection: section }));
}

export function configValue(state: SettingsState, key: string): string {
  return state.config[key]?.value ?? "";
}

const FRIENDLY: Record<string, string> = {
  "meeting.folder_mode": "folder meeting mode",
  "meeting.quick_mode": "quick meeting mode",
  "voice.programming_language": "answer language",
  "voice.answer_style": "answer style",
  "voice.capture_mic": "microphone capture",
  "voice.auto_screenshot": "automatic screenshots",
  "voice.stt_keyterms": "words to recognise",
  "profile.resume_path": "résumé file",
  "profile.profile_path": "profile file",
  "project.workspace_dir": "project folder",
  "ui.opacity": "opacity",
  "ui.click_through": "stealth mode",
  "ui.detect_calls": "call detection",
  "ui.suggest_folders": "folder suggestions",
  "ui.theme": "theme",
};

function humanAction(action: string): string {
  const words = String(action ?? "").replace(/_/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function friendlyName(key: string): string {
  return FRIENDLY[key] ?? humanAction(key.split(".").pop() ?? key);
}

export function languageLabel(value: string): string {
  const labels: Record<string, string> = {
    python: "Python",
    cpp: "C++",
    java: "Java",
    javascript: "JavaScript",
    typescript: "TypeScript",
    rust: "Rust",
    c: "C",
  };
  return labels[value] ?? humanAction(value);
}

export function modeName(value: string): string {
  return value === "notes" ? "Notes (transcribing only)" : "Assist (live answers)";
}

/** Persist one config key and report the outcome on the status line. */
export function saveKey(key: string, value: string): Promise<string> {
  return invoke<string>("config_set", { key, value })
    .then((saved) => {
      set((state) => ({
        ...state,
        config: state.config[key]
          ? { ...state.config, [key]: { ...state.config[key], value: saved } }
          : state.config,
      }));
      setStatus(`Saved ${friendlyName(key)}.`, true);
      return saved;
    })
    .catch((error) => {
      setStatus(`Could not save ${friendlyName(key)}: ${error}`, false);
      throw error;
    });
}

export function checkPermissions(request: string | null): Promise<void> {
  if (request) set((state) => ({ ...state, permissionBusy: request }));
  return invoke<PermissionList>("permissions_check", { request: request || null })
    .then((result) => {
      set((state) => ({
        ...state,
        permissionOwner: result.permissionOwner ?? null,
        permissions: {
          ...state.permissions,
          microphone: result.microphone,
          screen: result.screen,
          ...(request === "system-audio" ? { systemAudio: result.systemAudio } : {}),
        },
      }));
    })
    .catch((error) => setStatus(`Could not check permissions: ${error}`, false))
    .finally(() => set((state) => ({ ...state, permissionBusy: "" })));
}

function loadOptionsAndConfig(): Promise<void> {
  return invoke<SettingsOptions>("settings_options")
    .then((result) => {
      set((state) => ({ ...state, options: result ?? { languages: [], shortcuts: [] } }));
      return invoke<ConfigEntry[]>("config_list");
    })
    .then((entries) => {
      const config: Record<string, ConfigEntry> = {};
      for (const entry of entries ?? []) {
        if (visibleKey(entry.key)) config[entry.key] = entry;
      }
      set((state) => ({ ...state, config }));
    })
    .catch((error) => setStatus(`Could not load the configuration: ${error}`, false));
}

export function loadAccount(): Promise<void> {
  return invoke<AccountStatus>("account_status")
    .then((status) => set((state) => ({ ...state, account: status })))
    .catch((error) => {
      set((state) => ({ ...state, account: null }));
      setStatus(`Could not load the account: ${error}`, false);
    });
}

export function loadCredits(): Promise<void> {
  return invoke<ModeRates>("credits_status")
    .then((credits) => set((state) => ({ ...state, credits: credits ?? null })))
    .catch(() => set((state) => ({ ...state, credits: null })));
}

export function loadNotice(): Promise<void> {
  return invoke<NoticeView>("notice")
    .then((notice) => set((state) => ({ ...state, notice })))
    .catch((error) => {
      set((state) => ({ ...state, notice: null }));
      setStatus(`Could not load the notice: ${error}`, false);
    });
}

function loadFolders(): Promise<void> {
  return invoke<MeetingsView>("meetings_list")
    .then((view) =>
      set((state) => ({
        ...state,
        folders: view && Array.isArray(view.folders) ? view.folders : [],
      })),
    )
    .catch(() => set((state) => ({ ...state, folders: [] })));
}

/** Load everything the settings view shows. */
export function loadSettings(): void {
  void loadOptionsAndConfig();
  void loadAccount();
  void loadCredits();
  void loadNotice();
  void loadFolders();
  void checkPermissions(null);
}

export function startSignIn(): void {
  set((state) => ({
    ...state,
    signIn: { active: true, code: null, status: "Requesting a sign-in code…", failed: "" },
  }));
  setStatus("Opening the sign-in page…");
  void invoke("account_sign_in").catch((error) => {
    set((state) => ({
      ...state,
      signIn: { active: false, code: null, status: "", failed: `Could not start sign in: ${error}` },
    }));
    setStatus(`Could not start sign in: ${error}`, false);
  });
}

export function cancelSignIn(): void {
  void invoke("account_sign_in_cancel")
    .catch((error) => setStatus(`Could not cancel sign in: ${error}`, false))
    .finally(() =>
      set((state) => ({
        ...state,
        signIn: { active: false, code: null, status: "", failed: "" },
      })),
    );
}

export function signOut(): void {
  void invoke("account_sign_out")
    .then(() => setStatus("Signed out.", true))
    .catch((error) => setStatus(`Could not sign out: ${error}`, false))
    .finally(() => {
      set((state) => ({
        ...state,
        signIn: { active: false, code: null, status: "", failed: "" },
      }));
      void loadAccount();
      void loadCredits();
      void loadNotice();
    });
}

export function acceptNotice(): void {
  const notice = settingsStore.peek().notice;
  if (!notice || typeof notice.version !== "number") return;
  void invoke<number>("notice_accept", { version: notice.version })
    .then(() => setStatus("Notice accepted.", true))
    .catch((error) => setStatus(`Could not accept the notice: ${error}`, false));
}

export function setFolderMemory(id: string, memory: boolean): Promise<void> {
  return invoke<MeetingsView>("folder_set_memory", { id, memory })
    .then((view) =>
      set((state) => ({
        ...state,
        folders: view && Array.isArray(view.folders) ? view.folders : state.folders,
      })),
    )
    .catch((error) => {
      setStatus(`Could not save the folder: ${error}`, false);
      throw error;
    });
}

// ── Event wiring (once) ────────────────────────────────────────────────────

let wired = false;

export function initSettings(): () => void {
  if (wired) return () => {};
  wired = true;
  const unsubscribers: (() => void)[] = [];
  const add = <T,>(name: string, handler: (payload: T) => void) => {
    void listen<T>(name, handler).then((off) => unsubscribers.push(off));
  };

  add("signin-code", (payload: SignInCode) => {
    set((state) => ({
      ...state,
      signIn: {
        active: true,
        code: payload ?? null,
        status: "Waiting for approval… Enter this code on the FinalClues website:",
        failed: "",
      },
    }));
  });
  add("signin-status", (payload: { state?: string }) => {
    if (payload?.state === "slow_down") {
      set((state) => ({
        ...state,
        signIn: { ...state.signIn, status: "Still waiting for approval…" },
      }));
    }
  });
  add("signin-result", (payload: SignInResult) => {
    const result = payload ?? { ok: false };
    set((state) => ({
      ...state,
      signIn: { active: false, code: null, status: "", failed: "" },
    }));
    if (result.ok) {
      setStatus(`Signed in as ${result.email || "your account"}.`, true);
      void loadAccount();
      void loadCredits();
      void loadNotice();
    } else if (result.cancelled) {
      setStatus("Sign-in cancelled.");
      void loadAccount();
    } else {
      setStatus(`Sign-in failed: ${result.error || "unknown error"}`, false);
      void loadAccount();
    }
  });
  add("signed-out", () => {
    void loadAccount();
    void loadCredits();
  });
  add("refresh-account", () => {
    void loadAccount();
    void loadCredits();
  });
  add("hello-error", (payload: { code?: string }) => {
    if (payload?.code === "notice") void loadNotice();
    if (payload?.code === "plan" || payload?.code === "limit") {
      void loadAccount();
      void loadCredits();
    }
  });
  add("connection-status", (payload: { state?: string }) => {
    const connected = payload?.state === "connected";
    setStatus(`Connection: ${connected ? "connected" : "disconnected"}`, connected);
  });

  return () => {
    wired = false;
    for (const off of unsubscribers) off();
  };
}
