/**
 * Shapes returned by the Rust commands and emitted on Tauri events. They mirror
 * the `Serialize` structs in `crates/foxai-app/src` (camelCase) and the CLI
 * payloads; keeping them in one place makes the parity checklist easy to audit.
 */

export type Connection = "connecting" | "connected" | "reconnecting" | "offline";

export type Route = "home" | "meeting" | "settings";

export type CardKind =
  | "permissions"
  | "signed-out"
  | "notice"
  | "memory-notice"
  | "out-of-credits"
  | "reconnecting"
  | "offline"
  | "microphone"
  | "screen-recording"
  | "helper-missing"
  | "replaced"
  | "update-required"
  | "problem"
  | "idle";

export interface Card {
  kind: CardKind;
  message: string;
  hint?: string;
}

export type SignInPhase =
  | "starting"
  | "waiting"
  | "slow-down"
  | "denied"
  | "expired"
  | "cancelled"
  | "error";

export interface SignInInfo {
  userCode: string;
  verificationUri: string;
  verificationUriComplete: string;
  phase: SignInPhase;
  error: string;
}

export interface MeetingHeader {
  id: string;
  title: string;
  folderId?: string;
  folderName?: string;
  folderAuto?: boolean;
  readOnly: boolean;
  mode?: "notes" | "assist";
}

export interface SuggestedFolder {
  id: string;
  name: string;
}

/** How a shared workspace was chosen. */
export type WorkspaceSource = "manual" | "series" | "detected";

/** A folder the overlay offers to share with FinalClues (once per call). */
export interface SharePrompt {
  name: string;
  /** Path shortened with `~`. */
  path: string;
  /** `editor`, `terminal` or `recent_repo`. */
  source: string;
  appName: string;
}

/** The folder currently shared, for the status-bar chip. */
export interface SharedFolder {
  name: string;
  files: number;
  source: WorkspaceSource;
}

/** A non-blocking notice that a folder was shared automatically. */
export interface ShareNotice {
  name: string;
  source: WorkspaceSource;
}

/** The coach's "Connect <name>? Read-only." prompt (C14 §1). */
export interface ProjectPrompt {
  name: string;
  /** Path shortened with `~`. */
  path: string;
  appName: string;
}

/** A project the coach found but did not connect (the header chip). */
export interface DetectedProject {
  name: string;
}

/** The project folder currently shared, for the Settings row. */
export interface ProjectStatus {
  active: boolean;
  /** Path shortened with `~`. */
  path: string;
  name: string;
  files: number;
  /** `manual`, `series`, `detected`, or empty. */
  source: string;
}

export interface CallPrompt {
  app: string;
  title?: string;
  suggestedFolder?: SuggestedFolder;
  /** "detected" for a call the detector noticed; "manual" for the listen
   *  shortcut with no active meeting; "silence" for an active meeting that has
   *  gone quiet. */
  source?: "detected" | "manual" | "silence";
  /** For a `silence` prompt: how many silent minutes triggered it. */
  silenceMinutes?: number;
}

export interface OverlayState {
  route: Route;
  meeting?: MeetingHeader;
  call?: CallPrompt;
  sharePrompt?: SharePrompt;
  shared?: SharedFolder;
  shareNotice?: ShareNotice;
  projectPrompt?: ProjectPrompt;
  detectedProject?: DetectedProject;
  connection: Connection;
  listening: boolean;
  speechEngine: string;
  speechSlow: boolean;
  signedIn: boolean;
  email: string;
  balance: string;
  balanceWarning: boolean;
  noticePending: boolean;
  stealth: boolean;
  listenShortcut: string;
  modeShortcut: string;
  cycleTabsShortcut: string;
  /** Accelerator of `screenshot`, shown on the camera button (C15 §2). */
  screenshotShortcut: string;
  signIn?: SignInInfo;
  card?: Card;
}

export interface Folder {
  id: string;
  name: string;
  memory?: boolean;
  auto?: boolean;
}

export interface Meeting {
  id: string;
  title: string;
  created?: number;
  turns?: number;
  topic?: string;
  folderId?: string;
  folderName?: string;
  folderAuto?: boolean;
}

export interface MeetingsView {
  folders: Folder[];
  meetings: Meeting[];
}

export interface StoredAnswer {
  turnId?: string;
  view?: string;
  text?: string;
  sources?: { title?: string; date?: string }[];
  /** `"low"` when the model was unsure; absent when it was confident. */
  confidence?: string;
}

export interface StoredTurn {
  turnId?: string;
  at?: number;
  text: string;
}

export interface StoredMeeting {
  id: string;
  title?: string;
  transcript?: StoredTurn[];
  topics?: string[];
  answers?: StoredAnswer[];
}

export interface ConfigEntry {
  key: string;
  value: string;
  kind: string;
  description: string;
}

export interface ShortcutOption {
  key: string;
  action: string;
  accelerator: string;
  description: string;
}

export interface SettingsOptions {
  languages: string[];
  shortcuts: ShortcutOption[];
}

export interface AccountStatus {
  loggedIn: boolean;
  email: string;
  plan: string;
  balanceCents: number;
  minutes: number;
  unlimited: boolean;
  balance: string;
  buyUrl: string;
}

export interface NoticeView {
  version: number;
  url: string;
  markdown: string;
}

/** `telemetry_config` (C11): the switches and Sentry config for the webview. */
export interface TelemetryConfig {
  sentryEnabled: boolean;
  sentryDsn: string | null;
  release: string;
  environment: string;
  analyticsEnabled: boolean;
  home: string | null;
}

export type PermissionState = "granted" | "denied" | "silent" | "unknown";

export interface PermissionList {
  microphone: PermissionState;
  screen: PermissionState;
  systemAudio: PermissionState;
  permissionOwner: string | null;
}

/** `mode_rates` / `credits_status` (C7 v3/v4). */
export interface ModeRates {
  assistCreditsPerMinute?: number;
  notesCreditsPerMinute?: number;
  assistCentsPerMinute?: number;
  notesCentsPerMinute?: number;
  creditsTotal?: number;
  creditsPlan?: number;
  creditsPack?: number;
  creditsUnlimited?: boolean;
  planCode?: string;
  planName?: string;
  planMonthlyCredits?: number;
  planPeriodEnd?: string;
  planCancelAtPeriodEnd?: boolean;
  minsLeftAssist?: number;
  minsLeftNotes?: number;
}

export interface SignInCode {
  userCode: string;
  verificationUri: string;
  verificationUriComplete: string;
}

export interface SignInResult {
  ok: boolean;
  email?: string;
  cancelled?: boolean;
  error?: string;
}

export interface TranscriptPayload {
  turn_id?: string;
  text?: string;
}

export interface LlmStartPayload {
  messageId?: string;
}

export interface LlmChunkPayload {
  messageId?: string;
  delta?: string;
}

export interface LlmResponsePayload {
  messageId?: string;
  response?: string;
  /** `"low"` when the model was unsure; omitted when it was confident. */
  confidence?: string;
}

export interface WindowPayload {
  tab?: string;
  /** The primary `view` the router mapped (`workflow`, `code`, `project`, …). */
  view?: string;
  title?: string;
  delta?: string;
  first?: boolean;
  content?: string;
  turnId?: string;
  /** `"low"` when the model was unsure; omitted when it was confident. */
  confidence?: string;
  metadata?: { turnId?: string; title?: string };
}

export interface MemoryUsedPayload {
  turn_id?: string;
  count?: number;
  titles?: unknown;
  dates?: unknown;
  meetings?: { title?: string; date?: string }[];
}

export interface ScrollPayload {
  dy?: number;
  dx?: number;
  toBottom?: boolean;
}

export interface FocusPayload {
  node?: string;
}
