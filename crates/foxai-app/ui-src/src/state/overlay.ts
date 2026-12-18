import { invoke, invokeLogged, listen } from "../lib/bridge";
import { cueForMeetingChange, playCue } from "../lib/sounds";
import { minutesLeftLabel, creditsRateLabel, rateLabel } from "../lib/format";
import { mermaidNodeMatches } from "../lib/focus";
import { normalizeWhitespace, stripUnsureMarker } from "../lib/settled";
import type {
  Card,
  FocusPayload,
  LlmChunkPayload,
  LlmResponsePayload,
  LlmStartPayload,
  MeetingsView,
  MemoryUsedPayload,
  ModeRates,
  OverlayState,
  ProjectStatus,
  Route,
  ScrollPayload,
  TranscriptPayload,
  WindowPayload,
} from "../lib/types";
import {
  activeBoard,
  applyActive,
  applyFocusLocal,
  applyOps,
  applySnapshot,
  EMPTY_BOARD_STATE,
  type BoardSnapshotPayload,
  type BoardOpsPayload,
  type BoardState,
} from "./board";
import {
  applyCoachNote,
  applyCoachResolved,
  type CoachNote,
  type CoachNotePayload,
} from "./coach";
import {
  focusRequest,
  shouldFocusDesign,
  windowFocusTab,
  type FocusRequest,
} from "./focus";
import {
  activeContent,
  applyCoachFix,
  applyParsed,
  emptyItems,
  extractItems,
  selectItem as selectItemIn,
  selectVersion as selectVersionIn,
  stepItem,
  stepVersion,
  type ItemsState,
} from "./items";
import { applyPanelHistory, type PanelHistoryItem } from "./panel";
import {
  applyProjectActiveFile,
  applyProjectFiles,
  resetProject,
} from "./project";
import { createStore, useStore } from "./store";

export type TabName = "design" | "code" | "notes";
export const TABS: TabName[] = ["design", "code", "notes"];
export const MAX_HEARD_TURNS = 8;

export interface TabState {
  content: string;
  streamed: string;
  loading: boolean;
  sections: string[];
  section: number;
  /** Backend turn this answer belongs to, when the frame carried one. */
  turnId: string;
  /** Where the answer came from; `null` means a general answer. */
  source: AnswerSource | null;
  /** True when the answer is low confidence, so it is marked for review. */
  lowConfidence: boolean;
}

export interface HeardTurn {
  id: string;
  text: string;
  partial: boolean;
}

export interface MemoryUsed {
  count: number;
  titles: string[];
  dates: string[];
}

/** One earlier meeting an answer drew on, as persisted by the meeting store. */
export interface AnswerSourceMeeting {
  title: string;
  date: string;
}

/**
 * Where an answer came from: earlier meetings, or the model's general
 * knowledge (`meetings` empty / `null`).
 */
export interface AnswerSource {
  /** Up to a handful of named meetings the answer drew on, in order. */
  meetings: AnswerSourceMeeting[];
  /** Total meetings used; may be larger than `meetings.length`. */
  count: number;
}

/** The streaming/final spoken answer. */
export interface SayState {
  final: string;
  buffer: string;
  live: boolean;
  /** Backend turn this answer belongs to, when the frame carried one. */
  turnId: string;
  /** Where the answer came from; `null` means a general answer. */
  source: AnswerSource | null;
  /** True when the answer is low confidence, so it is marked for review. */
  lowConfidence: boolean;
}

export interface OverlayStoreState {
  overlay: OverlayState;
  route: Route;
  routeStack: Route[];
  meetingReadOnly: boolean;
  currentSection: string | null;
  reveal: { section: string; nonce: number } | null;
  meetings: MeetingsView;
  meetingsLoaded: boolean;
  homeError: string | null;
  modeRates: ModeRates | null;
  modeRatesLoaded: boolean;
  tabs: Record<TabName, TabState>;
  activeTab: TabName;
  heard: HeardTurn[];
  topicText: string;
  meetingTopic: string;
  say: SayState;
  sayError: string | null;
  pendingFocus: string;
  /** The design board (C13); the server is the source of truth. */
  board: BoardState;
  /** Coach notes for the Code tab (C14), newest first. */
  coachNotes: CoachNote[];
  /** The Code tab's on-screen items and their versions (whole meeting). */
  items: ItemsState;
  /** Archived panel topics, newest first (C15 §1). */
  panelHistory: PanelHistoryItem[];
  /** True after `panel.clear`, until the next answer fills the panel. */
  panelCleared: boolean;
  /** The tab content that just started asked to be shown (C13/C15). */
  focusTab: FocusRequest | null;
  /** The project file the notes are filtered to (empty for all). */
  selectedFile: string;
  /** When the user last picked `selectedFile`, 0 for an automatic pick. */
  selectedFileAt: number;
  /** When the last coach note or resolved frame arrived, 0 for none. */
  coachReviewAt: number;
  /** True while the camera button's screenshot is in flight (C15 §2). */
  cameraBusy: boolean;
  /** A short camera error, shown as a toast and auto-dismissed. */
  cameraError: string | null;
  memoryUsed: MemoryUsed | null;
  /** Sources from `memory-used` frames, keyed by backend turn id. */
  memoryByTurn: Record<string, AnswerSource>;
  modeToast: string | null;
  toast: string | null;
  active: boolean;
  opacity: number;
  helpOpen: boolean;
  askFocused: boolean;
  /** True once the first `overlay_state` has arrived. */
  booted: boolean;
}

function emptyTab(): TabState {
  return {
    content: "",
    streamed: "",
    loading: false,
    sections: [],
    section: 0,
    turnId: "",
    source: null,
    lowConfidence: false,
  };
}

function emptyTabs(): Record<TabName, TabState> {
  return { design: emptyTab(), code: emptyTab(), notes: emptyTab() };
}

const INITIAL_OVERLAY: OverlayState = {
  route: "home",
  connection: "connecting",
  listening: false,
  speechEngine: "",
  speechSlow: false,
  signedIn: false,
  email: "",
  balance: "",
  balanceWarning: false,
  noticePending: false,
  stealth: false,
  listenShortcut: "",
  modeShortcut: "",
  cycleTabsShortcut: "",
  screenshotShortcut: "",
};

export const overlayStore = createStore<OverlayStoreState>({
  overlay: INITIAL_OVERLAY,
  route: "home",
  routeStack: [],
  meetingReadOnly: false,
  currentSection: null,
  reveal: null,
  meetings: { folders: [], meetings: [] },
  meetingsLoaded: false,
  homeError: null,
  modeRates: null,
  modeRatesLoaded: false,
  tabs: emptyTabs(),
  activeTab: "design",
  heard: [],
  topicText: "",
  meetingTopic: "",
  say: {
    final: "",
    buffer: "",
    live: false,
    turnId: "",
    source: null,
    lowConfidence: false,
  },
  sayError: null,
  pendingFocus: "",
  board: EMPTY_BOARD_STATE,
  coachNotes: [],
  items: emptyItems(),
  panelHistory: [],
  panelCleared: false,
  focusTab: null,
  selectedFile: "",
  selectedFileAt: 0,
  coachReviewAt: 0,
  cameraBusy: false,
  cameraError: null,
  memoryUsed: null,
  memoryByTurn: {},
  modeToast: null,
  toast: null,
  active: false,
  opacity: 0.95,
  helpOpen: false,
  askFocused: false,
  booted: false,
});

export function useOverlay<S>(selector: (state: OverlayStoreState) => S): S {
  return useStore(overlayStore, selector);
}

function set(updater: (state: OverlayStoreState) => OverlayStoreState): void {
  overlayStore.set(updater);
}

// ── Derived helpers ────────────────────────────────────────────────────────

export function liveMeeting(state: OverlayStoreState): boolean {
  return state.route === "meeting" && !state.meetingReadOnly;
}

export function meetingMode(state: OverlayStoreState): "notes" | "assist" {
  const mode = state.overlay.meeting?.mode;
  return mode === "notes" ? "notes" : "assist";
}

export function isNotesMode(state: OverlayStoreState): boolean {
  return liveMeeting(state) && meetingMode(state) === "notes";
}

export function modeLabel(mode: "notes" | "assist"): string {
  return mode === "notes" ? "Notes" : "Assist";
}

export function tabText(tab: TabState): string {
  return tab.streamed || tab.content;
}

/** True when a tab has something to show, including the board and coach notes. */
export function tabHasContent(
  state: OverlayStoreState,
  name: TabName,
): boolean {
  if (state.panelCleared) return false;
  if (name === "design") return activeBoard(state.board) !== null;
  if (name === "code")
    return (
      state.items.items.length > 0 ||
      state.coachNotes.length > 0 ||
      Boolean(state.overlay.shared) ||
      tabText(state.tabs.code).trim().length > 0
    );
  return tabText(state.tabs[name]).trim().length > 0;
}

/** The current activity line shown in the connection tooltip. */
export function activityText(state: OverlayStoreState): string {
  if (isNotesMode(state)) return "Notes mode — transcribing";
  const writing = TABS.find((name) => state.tabs[name].loading);
  if (writing) {
    return {
      design: "Drawing the design…",
      code: "Writing code…",
      notes: "Writing notes…",
    }[writing];
  }
  if (state.say.live) return "Writing your answer…";
  const last = state.heard[state.heard.length - 1];
  if (last?.partial) return "Hearing the question…";
  return "";
}

/** The meeting's rate hint (one rate for every meeting), or "". */
export function currentRateHint(state: OverlayStoreState): string {
  const rates = state.modeRates;
  if (!rates) return "";
  const rate =
    creditsRateLabel(rates.assistCreditsPerMinute) ||
    rateLabel(rates.assistCentsPerMinute);
  const left = minutesLeftLabel(rates.minsLeftAssist);
  const parts: string[] = [];
  if (rate) parts.push(`≈ ${rate}`);
  if (left) parts.push(left);
  return parts.join(" · ");
}

/** The meeting name: the user's title when meaningful, else the AI topic. */
export function meetingDisplayName(state: OverlayStoreState): string {
  const title = state.overlay.meeting?.title?.trim() ?? "";
  if (title && !isPlaceholderTitle(title)) return title;
  return state.meetingTopic;
}

function isPlaceholderTitle(title: string): boolean {
  const PLACEHOLDER = /^(?:meeting|new meeting|meeting\s+\d{4}-\d{2}-\d{2})$/i;
  const CALL =
    /^(?:zoom|microsoft teams|teams|webex|facetime|slack huddle|google meet) call$/i;
  return PLACEHOLDER.test(title) || CALL.test(title);
}

// ── Route handling ─────────────────────────────────────────────────────────

const ROUTES: Route[] = ["home", "meeting", "settings"];

/** True between an Earlier restore and the board snapshot that answers it. */
let pendingBoardRestore = false;

function applyRoute(
  route: string,
  section: string | null,
  options: { push?: boolean } = {},
): void {
  const opts = options;
  const next: Route = ROUTES.includes(route as Route)
    ? (route as Route)
    : "home";
  const current = overlayStore.peek();
  if (next === current.route && next !== "settings") {
    set((state) => ({ ...state, currentSection: section ?? null }));
    return;
  }
  if (next === current.route && next === "settings") {
    const target = section ?? current.currentSection;
    set((state) => ({
      ...state,
      currentSection: target,
      reveal: target
        ? { section: target, nonce: (state.reveal?.nonce ?? 0) + 1 }
        : state.reveal,
    }));
    return;
  }
  const stack = current.routeStack.slice();
  if (opts.push !== false && next !== current.route) {
    if (next === "home") stack.length = 0;
    else if (current.route) stack.push(current.route);
  }
  set((state) => ({
    ...state,
    route: next,
    routeStack: stack,
    currentSection: section ?? null,
    helpOpen: false,
  }));
  if (next === "home") void loadMeetings();
}

export function goBack(): void {
  const state = overlayStore.peek();
  const stack = state.routeStack.slice();
  const target = stack.pop() ?? "home";
  set((s) => ({
    ...s,
    route: target,
    routeStack: stack,
    currentSection: null,
  }));
  void invoke("overlay_navigate", { route: target, section: null }).catch(
    () => {},
  );
}

// ── Actions ────────────────────────────────────────────────────────────────

export function toggleVoice(): void {
  void invoke("overlay_toggle_voice").catch(() => {});
}

export function clearSession(): void {
  void invoke("overlay_clear_session").catch(() => {});
}

export function openSettings(section?: string): void {
  void invoke("open_settings", section ? { section } : {}).catch(() => {});
}

export function closeWindow(): void {
  void invoke("close_window").catch(() => {});
}

export function openBuyPage(): void {
  void invoke("open_buy_page").catch((error) => console.warn(error));
}

export function retry(): void {
  void invoke("overlay_retry").catch(() => {});
}

export function openPrivacy(kind: "microphone" | "screen"): void {
  void invoke("open_privacy_settings", { kind }).catch(() => {});
}

export function dismissOverlay(): void {
  void invoke("overlay_dismiss").catch(() => {});
}

export function quitApp(): void {
  void invoke("quit_app").catch(() => {});
}

export function openUrl(url: string): void {
  void invoke("open_url", { url }).catch((error) => console.warn(error));
}

export function copyText(text: string): void {
  void invoke("copy_text", { text }).catch(() => {});
}

export function setOverlayFocus(focusable: boolean): void {
  void invoke("overlay_focus", { focusable }).catch(() => {});
}

export function overlayPage(next: boolean): void {
  void invoke("overlay_page", { next }).catch(() => {});
}

export function overlayFit(height: number): void {
  void invoke("overlay_fit", { height }).catch(() => {});
}

/** The panel sizes for the display under the cursor (see `FluidPanel`). */
export interface OverlayGeometry {
  /** The compact home start card's width. */
  compact: number;
  /** The live meeting's reading width. */
  wide: number;
  /** The tallest the window may get. */
  maxHeight: number;
}

/**
 * The sizes the page animates the panel between, or `null` when the bridge is
 * unavailable (a plain browser during development).
 */
export function overlayGeometry(): Promise<OverlayGeometry | null> {
  return invoke<OverlayGeometry>("overlay_geometry")
    .then((value) =>
      value && Number(value.compact) > 0 && Number(value.wide) > 0
        ? value
        : null,
    )
    .catch(() => null);
}

/**
 * Resize the native window to an explicit logical size. The page calls this to
 * grow the window before it animates the panel and to shrink it afterwards.
 */
export function overlaySize(width: number, height: number): void {
  void invoke("overlay_size", { width, height }).catch(() => {});
}

export function overlayRegions(regions: number[][]): void {
  void invoke("overlay_regions", { regions }).catch(() => {});
}

export function overlayDrag(): void {
  void invoke("overlay_drag").catch(() => {});
}

export function setModeToast(message: string | null): void {
  set((state) => ({ ...state, modeToast: message }));
}

export function setHelpOpen(open: boolean): void {
  set((state) => ({ ...state, helpOpen: open }));
}

export function setActiveTab(name: TabName): void {
  if (!TABS.includes(name)) return;
  set((state) => ({ ...state, activeTab: name }));
}

/**
 * Ask the meeting view to select `name` because content just started there.
 *
 * Unlike a plain tab click this is keyed (`focusTab.seq`), so content that
 * arrives for a tab the user is not reading brings that tab up exactly once.
 */
function requestTabFocus(
  state: OverlayStoreState,
  name: TabName,
): OverlayStoreState {
  return { ...state, focusTab: focusRequest(state.focusTab, name) };
}

/** The user picked a design-board tab (C13 `board.select`). */
export function boardSelect(id: string): void {
  set((state) => ({ ...state, board: applyActive(state.board, id) }));
  void invoke("board_select", { board: id }).catch((error) =>
    console.warn("[overlay] board.select failed", error),
  );
}

/** The user clicked a design board block (C13 `board.focus`; empty clears). */
export function boardFocus(block: string): void {
  const state = overlayStore.peek();
  const board = activeBoard(state.board);
  if (!board) return;
  set((current) => ({
    ...current,
    board: applyFocusLocal(current.board, board.id, block),
  }));
  void invoke("board_focus", { block }).catch((error) =>
    console.warn("[overlay] board.focus failed", error),
  );
}

/** Restore an archived panel topic (C15 `panel.restore`). */
export function restorePanel(item: PanelHistoryItem): void {
  if (!item.id) return;
  // A restored board arrives as board.snapshot; the next one asks for Design.
  pendingBoardRestore = item.view === "board";
  void invoke("panel_restore", { id: item.id, item: item.raw }).catch((error) =>
    console.warn("[overlay] panel.restore failed", error),
  );
}

/** Filter the Code tab's notes to one project file; the same file clears it. */
export function selectFile(path: string): void {
  if (!path) return;
  set((state) => ({
    ...state,
    selectedFile: path,
    selectedFileAt: Date.now(),
  }));
}

/** Open a file the coach pointed at, without counting as a manual pick. */
export function autoSelectFile(path: string): void {
  if (!path) return;
  set((state) => ({
    ...state,
    selectedFile: path,
    selectedFileAt: 0,
  }));
}

/** Clear the camera error toast (also its auto-dismiss timer). */
export function hideCameraError(): void {
  set((state) => (state.cameraError ? { ...state, cameraError: null } : state));
}

/** Show every note again. */
export function clearSelectedFile(): void {
  set((state) =>
    state.selectedFile
      ? { ...state, selectedFile: "", selectedFileAt: 0 }
      : state,
  );
}

/** Take the screenshot-shortcut capture from the header's camera button. */
export function cameraCapture(): void {
  set((state) => ({ ...state, cameraBusy: true, cameraError: null }));
  void invoke("camera_capture").catch((error) => {
    console.warn("[overlay] camera capture failed", error);
    set((state) => ({
      ...state,
      cameraBusy: false,
      cameraError: "The screenshot could not be taken.",
    }));
  });
}

export function cycleTab(): void {
  const state = overlayStore.peek();
  const withContent = TABS.filter((name) => tabHasContent(state, name));
  if (!withContent.length) return;
  const at = withContent.indexOf(state.activeTab);
  setActiveTab(withContent[(at + 1) % withContent.length]);
}

export function switchMode(mode: "notes" | "assist"): void {
  if (!liveMeeting(overlayStore.peek())) return;
  void invoke("meeting_set_mode", { mode })
    .then(() => setModeToast(null))
    .catch((error) => console.warn("[overlay] could not switch mode", error));
}

export function requestAskFocus(): void {
  const state = overlayStore.peek();
  if (!liveMeeting(state)) return;
  if (isNotesMode(state)) showModeToast();
  if (state.askFocused) return;
  set((s) => ({ ...s, askFocused: true }));
  void invoke("overlay_focus", { focusable: true }).catch(() => {});
}

export function releaseAskFocus(): void {
  const state = overlayStore.peek();
  if (!state.askFocused) return;
  set((s) => ({ ...s, askFocused: false }));
  void invoke("overlay_focus", { focusable: !liveMeeting(state) }).catch(
    () => {},
  );
}

export function showModeToast(message?: string): void {
  set((state) => ({
    ...state,
    modeToast: message || "Switch to Assist to ask",
  }));
}

export function hideModeToast(): void {
  set((state) => ({ ...state, modeToast: null }));
}

export async function submitQuestion(text: string): Promise<boolean> {
  const value = text.trim();
  if (!value) return false;
  const state = overlayStore.peek();
  if (isNotesMode(state)) {
    showModeToast();
    return false;
  }
  try {
    await invoke("meeting_ask", { text: value });
    set((s) => ({ ...s, sayError: null }));
    return true;
  } catch (error) {
    if (String(error).includes("mode_notes")) showModeToast();
    else showModeToast("Could not ask just now. Try again in a moment.");
    return false;
  }
}

export function loadModeRates(): void {
  if (overlayStore.peek().modeRatesLoaded) return;
  set((state) => ({ ...state, modeRatesLoaded: true }));
  void invoke<ModeRates>("mode_rates")
    .then((rates) => set((state) => ({ ...state, modeRates: rates ?? null })))
    .catch(() => set((state) => ({ ...state, modeRates: null })));
}

export function loadMeetings(): Promise<void> {
  return invoke<MeetingsView>("meetings_list")
    .then((view) => {
      set((state) => ({
        ...state,
        meetings:
          view && typeof view === "object"
            ? view
            : { folders: [], meetings: [] },
        meetingsLoaded: true,
        homeError: null,
      }));
    })
    .catch((error) => {
      set((state) => ({
        ...state,
        homeError: String(error),
        meetingsLoaded: true,
      }));
    });
}

export function setHomeError(message: string | null): void {
  set((state) => ({ ...state, homeError: message }));
}

export async function startMeeting(
  folderId: string | null,
  sourceApp?: string,
  title?: string,
): Promise<void> {
  resetSession();
  try {
    await invoke("meeting_start", {
      title: title || null,
      folder: folderId || null,
      sourceApp: sourceApp || null,
    });
    set((state) => ({
      ...state,
      route: "meeting",
      meetingReadOnly: false,
      currentSection: null,
    }));
  } catch (error) {
    if (!String(error).includes("memory-notice")) {
      setHomeError(`Could not start the meeting: ${error}`);
    }
  }
}

export async function endMeeting(): Promise<void> {
  try {
    await invoke("meeting_end");
    set((state) => ({
      ...state,
      route: "home",
      meetingReadOnly: false,
      modeRates: null,
      modeRatesLoaded: false,
    }));
  } catch (error) {
    setHomeError(`Could not end the meeting: ${error}`);
  }
}

export function dismissCallPrompt(): void {
  void invoke("meeting_dismiss_prompt").catch(() => {});
}

// ── Project sharing ────────────────────────────────────────────────────────

/** Accept the offered project folder for this call. */
export function shareAccept(): void {
  void invoke("share_accept").catch((error) =>
    console.warn("[overlay] share failed", error),
  );
}

/** Pick another folder for this call (native picker). */
export function sharePickAnother(): void {
  void invoke("share_pick_another").catch((error) =>
    console.warn("[overlay] picker failed", error),
  );
}

/** Dismiss the offered folder for this call. */
export function shareDismiss(): void {
  void invoke("share_dismiss").catch(() => {});
}

/** Accept the coach's "Connect <name>? Read-only." prompt (C14 §1). */
export function projectConnect(): void {
  void invoke("project_connect").catch((error) =>
    console.warn("[overlay] project connect failed", error),
  );
}

/** Decline the coach's prompt for this meeting (the header chip stays). */
export function projectDismiss(): void {
  void invoke("project_dismiss").catch(() => {});
}

/** Stop sharing the project folder. */
export function shareStop(): Promise<void> {
  return invoke("workspace_stop")
    .then(() => {})
    .catch((error) => {
      console.warn("[overlay] stop sharing failed", error);
    });
}

/** Change the manual project folder (native picker). Resolves when it closes. */
export function workspaceChange(): Promise<void> {
  return invoke("workspace_change")
    .then(() => {})
    .catch((error) => {
      console.warn("[overlay] change folder failed", error);
    });
}

/** The project folder currently shared, for the Settings row. */
export const projectStatusStore = createStore<{
  status: ProjectStatus | null;
  loaded: boolean;
}>({
  status: null,
  loaded: false,
});

export function useProjectStatus(): {
  status: ProjectStatus | null;
  loaded: boolean;
} {
  return useStore(projectStatusStore, (state) => state);
}

export function loadProjectStatus(): void {
  void invoke<ProjectStatus>("project_status")
    .then((status) =>
      projectStatusStore.set(() => ({ status: status ?? null, loaded: true })),
    )
    .catch(() =>
      projectStatusStore.set(() => ({ status: null, loaded: true })),
    );
}

export function newCallMeeting(): void {
  const call = overlayStore.peek().overlay.call;
  void startMeeting(null, call?.app ?? "", call?.title ?? "");
}

export function continueCall(folderId: string): void {
  const call = overlayStore.peek().overlay.call;
  void startMeeting(folderId, call?.app ?? "", call?.title ?? "");
}

// "Save as folder" panel visibility (the live meeting route).
export const saveFolderStore = createStore<{ open: boolean }>({ open: false });
export function openSaveFolder(): void {
  const meeting = overlayStore.peek().overlay.meeting;
  if (!meeting?.folderAuto) return;
  saveFolderStore.set(() => ({ open: true }));
  // The live meeting is normally non-focusable; the name field needs keys.
  void invoke("overlay_focus", { focusable: true }).catch(() => {});
}
export function closeSaveFolder(): void {
  saveFolderStore.set(() => ({ open: false }));
  const live = liveMeeting(overlayStore.peek());
  void invoke("overlay_focus", { focusable: !live }).catch(() => {});
}
export function saveAsFolder(name: string): Promise<void> {
  const meeting = overlayStore.peek().overlay.meeting;
  if (!meeting) return Promise.resolve();
  return saveMeetingAsFolder(meeting.id, name).then(() => closeSaveFolder());
}

export function createFolderAndStart(name: string): void {
  const value = name.trim();
  if (!value) return;
  void invoke<MeetingsView>("folder_create", { name: value })
    .then((view) => {
      set((state) => ({ ...state, meetings: view }));
      const folder = (view.folders ?? []).find((entry) => entry.name === value);
      if (!folder) {
        setHomeError("Could not find the new Series.");
        return;
      }
      const call = overlayStore.peek().overlay.call;
      void startMeeting(folder.id, call?.app ?? "", call?.title ?? "");
    })
    .catch((error) => setHomeError(`Could not create the Series: ${error}`));
}

export function saveMeetingAsFolder(id: string, name: string): Promise<void> {
  return invoke<MeetingsView>("meeting_save_as_folder", { id, name }).then(
    (view) => {
      set((state) => ({ ...state, meetings: view }));
    },
  );
}

export function memoryNoticeAccept(): Promise<void> {
  return invoke("memory_notice_accept").then(() => {});
}

export function acceptNotice(): Promise<void> {
  return invoke<{ version: number }>("notice").then((notice) =>
    invoke("notice_accept", { version: notice.version }).then(() => {}),
  );
}

export function startSignIn(): void {
  void invoke("account_sign_in").catch((error) => {
    console.warn("[overlay] could not start sign in", error);
  });
}

export function cancelSignIn(): void {
  void invoke("account_sign_in_cancel").catch((error) => {
    console.warn("[overlay] could not cancel sign in", error);
  });
}

// ── Session (heard / say / tabs) ───────────────────────────────────────────

function upsertTurn(turnId: string, text: string, partial: boolean): void {
  const value = String(text ?? "").trim();
  if (!value) return;
  set((state) => {
    const id = String(turnId ?? "");
    const heard = state.heard.slice();
    const existing = heard.findIndex((entry) => entry.id === id && id !== "");
    if (existing === -1) {
      heard.push({ id, text: value, partial });
    } else {
      heard[existing] = { ...heard[existing], text: value, partial };
    }
    while (heard.length > MAX_HEARD_TURNS) heard.shift();
    return { ...state, heard };
  });
}

export function resetSession(): void {
  pendingBoardRestore = false;
  set((state) => ({
    ...state,
    heard: [],
    topicText: "",
    meetingTopic: "",
    meetingReadOnly: false,
    say: {
      final: "",
      buffer: "",
      live: false,
      turnId: "",
      source: null,
      lowConfidence: false,
    },
    sayError: null,
    modeRates: null,
    modeRatesLoaded: false,
    tabs: emptyTabs(),
    pendingFocus: "",
    board: EMPTY_BOARD_STATE,
    coachNotes: [],
    items: emptyItems(),
    panelHistory: [],
    panelCleared: false,
    focusTab: null,
    selectedFile: "",
    selectedFileAt: 0,
    coachReviewAt: 0,
    cameraBusy: false,
    cameraError: null,
    memoryUsed: null,
    memoryByTurn: {},
    modeToast: null,
    askFocused: false,
  }));
  resetProject();
  clearFocusClasses();
}

/** Re-exported so callers keep importing it from the state layer. */
export { stripUnsureMarker } from "../lib/settled";

/**
 * Whether an answer is low confidence: the frame's `confidence` marker or the
 * legacy `[unsure]` prefix (already stripped from the text).
 */
function isLowConfidence(confidence: unknown, markerLow: boolean): boolean {
  return String(confidence ?? "").toLowerCase() === "low" || markerLow;
}

// ── Diagram focus ──────────────────────────────────────────────────────────

function clearFocusClasses(): void {
  document
    .querySelectorAll(".fox-focus")
    .forEach((el) => el.classList.remove("fox-focus"));
}

function focusNodeMatches(node: string, group: Element): boolean {
  return mermaidNodeMatches(node, group.getAttribute("data-id"), group.id);
}

function applyFocus(node: string): boolean {
  clearFocusClasses();
  if (!node) return true;
  let matched = false;
  const scope = document.querySelector("#tab-design") ?? document;
  scope.querySelectorAll("svg g.node").forEach((group) => {
    if (!focusNodeMatches(node, group)) return;
    group.classList.add("fox-focus");
    matched = true;
  });
  return matched;
}

function focusLLMNode(node: string): void {
  const wanted = String(node ?? "");
  const applied = applyFocus(wanted);
  set((state) => ({ ...state, pendingFocus: applied ? "" : wanted }));
}

export function applyPendingFocus(): void {
  const pending = overlayStore.peek().pendingFocus;
  if (!pending) return;
  if (applyFocus(pending)) set((state) => ({ ...state, pendingFocus: "" }));
}

// ── Scrolling ──────────────────────────────────────────────────────────────

/** How close to the bottom still counts as "at the bottom" for auto-scroll. */
export const NEAR_BOTTOM_PX = 48;

function isNearBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_BOTTOM_PX;
}

function scrollCurrent(message: ScrollPayload | undefined): void {
  if (!message) return;
  if (message.toBottom) {
    document.querySelectorAll<HTMLElement>("[data-scroll]").forEach((el) => {
      if (el.hidden || el.offsetParent === null) return;
      // Do not yank a reader who has scrolled up back to the bottom.
      if (!isNearBottom(el)) return;
      el.scrollTop = el.scrollHeight;
    });
    return;
  }
  const state = overlayStore.peek();
  if (state.route !== "meeting") return;
  const dy = Number(message.dy) || 0;
  const dx = Number(message.dx) || 0;
  if (!dy && !dx) return;
  const panel = document.querySelector<HTMLElement>(
    `#tab-${state.activeTab}:not([hidden])`,
  );
  const candidates = [
    ...(panel ? [panel, ...panel.querySelectorAll<HTMLElement>("[data-scroll]")] : []),
    ...["#say", "#heard"].flatMap((selector) => {
      const el = document.querySelector<HTMLElement>(`${selector}:not([hidden])`);
      return el ? [el] : [];
    }),
  ];
  const target = scrollTarget(candidates, dy !== 0 ? "y" : "x");
  if (!target) return;
  target.scrollBy({
    top: scrollStep(dy, target.clientHeight),
    left: scrollStep(dx, target.clientWidth),
    behavior: "auto",
  });
}

/**
 * The box a scroll shortcut moves: the innermost visible one in the active tab
 * that can scroll on that axis (a file preview or the items body inside a tab
 * that itself never scrolls), else the tab itself, then the spoken answer.
 */
export function scrollTarget(
  candidates: HTMLElement[],
  axis: "x" | "y",
): HTMLElement | null {
  const canScroll = (el: HTMLElement) =>
    !el.hidden &&
    el.offsetParent !== null &&
    (axis === "y"
      ? el.scrollHeight > el.clientHeight + 1
      : el.scrollWidth > el.clientWidth + 1);
  const scrollable = candidates.filter(canScroll);
  // Inside the tab, a deeper box wins; the tab comes first in the list, so the
  // last scrollable entry that sits inside the tab is the deepest one.
  const panel = candidates[0];
  const inner = scrollable.filter(
    (el) => el !== panel && panel?.contains(el),
  );
  if (inner.length) return inner[inner.length - 1];
  return scrollable[0] ?? null;
}

/** The Rust side sends ±40px a press; move most of a screen instead. */
export function scrollStep(delta: number, size: number): number {
  if (!delta) return 0;
  return Math.sign(delta) * Math.max(80, Math.round(0.8 * size));
}

// ── Overlay state ──────────────────────────────────────────────────────────

/** The live (not read-only) meeting the overlay showed last, for the cues. */
let cueMeetingId = "";

function liveMeetingId(state: OverlayState | undefined): string {
  if (!state || state.route !== "meeting") return "";
  const meeting = state.meeting;
  if (!meeting || meeting.readOnly) return "";
  return String(meeting.id ?? "");
}

function applyState(state: OverlayState): void {
  const wasBooted = overlayStore.peek().booted;
  const nextMeeting = liveMeetingId(state);
  const cue = cueForMeetingChange(cueMeetingId, nextMeeting);
  cueMeetingId = nextMeeting;
  // The first state after the page loads is a reload, not a meeting start.
  if (cue && wasBooted) playCue(cue);
  set((s) => ({ ...s, overlay: state ?? INITIAL_OVERLAY, booted: true }));
  const route = String(state?.route ?? "home");
  if (route !== overlayStore.peek().route) {
    applyRoute(route, null, { push: true });
  }
  if (liveMeeting(overlayStore.peek())) loadModeRates();
}

function applyMemoryUsed(payload: MemoryUsedPayload | undefined): void {
  if (!payload) return;
  const toList = (value: unknown): string[] => {
    if (Array.isArray(value)) {
      return value
        .map((entry) => {
          if (typeof entry === "string") return entry;
          if (entry && typeof entry === "object") {
            const record = entry as { title?: string; date?: string };
            return String(record.title ?? record.date ?? "");
          }
          return "";
        })
        .filter(Boolean);
    }
    return typeof value === "string" && value ? [value] : [];
  };
  let titles = toList(payload.titles);
  let dates = toList(payload.dates);
  if (!titles.length && Array.isArray(payload.meetings)) {
    titles = payload.meetings
      .map((m) => (m?.title ? String(m.title) : ""))
      .filter(Boolean);
    dates = payload.meetings.map((m) => (m?.date ? String(m.date) : ""));
  }
  const count = Number(payload.count) || titles.length || 0;
  const turnId = String(payload.turn_id ?? "");
  const source: AnswerSource | null =
    count > 0
      ? {
          meetings: titles.map((title, index) => ({
            title,
            date: dates[index] ?? "",
          })),
          count: Math.max(count, titles.length),
        }
      : null;
  set((state) => {
    const memoryByTurn =
      turnId && source
        ? { ...state.memoryByTurn, [turnId]: source }
        : state.memoryByTurn;
    const say =
      turnId && source && state.say.turnId === turnId
        ? { ...state.say, source }
        : state.say;
    let tabs = state.tabs;
    if (turnId && source) {
      for (const name of TABS) {
        if (tabs[name].turnId === turnId && tabs[name].source !== source) {
          tabs = { ...tabs, [name]: { ...tabs[name], source } };
        }
      }
    }
    return {
      ...state,
      memoryUsed: count > 0 ? { count, titles, dates } : null,
      memoryByTurn,
      say,
      tabs,
    };
  });
}

function applyMeetingMode(): void {
  const state = overlayStore.peek();
  const next = meetingMode(state);
  if (next === "notes") {
    set((s) => ({
      ...s,
      tabs: {
        design: { ...s.tabs.design, loading: false, streamed: "" },
        code: { ...s.tabs.code, loading: false, streamed: "" },
        notes: { ...s.tabs.notes, loading: false, streamed: "" },
      },
      say: { ...s.say, live: false, buffer: "" },
      sayError: null,
    }));
  } else {
    set((s) => ({ ...s, modeToast: null }));
  }
}

// ── Command palette (global shortcuts and the menu bar) ────────────────────

export function runCommand(name: string | undefined): void {
  const state = overlayStore.peek();
  if (name === "help") {
    if (state.route !== "meeting") {
      void invoke("overlay_navigate", {
        route: "settings",
        section: "shortcuts",
      }).catch(() => {});
      return;
    }
    set((s) => ({ ...s, helpOpen: !s.helpOpen }));
  } else if (name === "confirm") {
    const primary = document.querySelector<HTMLButtonElement>(
      "#cards .button-primary:not(:disabled)",
    );
    primary?.click();
  } else if (name === "dismiss") {
    if (state.helpOpen) {
      set((s) => ({ ...s, helpOpen: false }));
      return;
    }
    const close = Array.from(
      document.querySelectorAll<HTMLButtonElement>("#cards .button"),
    ).find((el) =>
      /^(Done|Dismiss|Cancel|Hide)$/.test(el.textContent?.trim() ?? ""),
    );
    close?.click();
  } else if (name === "item_next" || name === "item_prev") {
    itemStep(name === "item_next" ? 1 : -1);
  } else if (name === "version_next" || name === "version_prev") {
    versionStep(name === "version_next" ? 1 : -1);
  } else if (name === "copy") {
    const shown =
      state.activeTab === "code" && state.items.items.length > 0
        ? activeContent(state.items)
        : "";
    if (shown) {
      copyText(shown);
      return;
    }
    const code =
      state.activeTab === "code"
        ? document.querySelector<HTMLElement>("#tab-code pre code")
        : null;
    const text = code
      ? code.textContent
      : stripUnsureMarker(state.say.final || state.say.buffer).text;
    if (text) copyText(text);
  }
}

// ── Board and window frames ────────────────────────────────────────────────

/** A `coach-note`: a new note in the Code tab; it never steals focus. */
export function applyCoachNoteFrame(payload: CoachNotePayload): void {
  set((state) => {
    // A note with corrected code is a new version of that file's fix item; a
    // note without code stays a one-line note.
    const items = applyCoachFix(state.items, payload, Date.now());
    return {
      ...state,
      coachNotes: applyCoachNote(state.coachNotes, payload),
      items,
      coachReviewAt: Date.now(),
    };
  });
}

// ── Code items (versions per file or snippet) ─────────────────────────────

function withItems(
  update: (items: ItemsState) => ItemsState,
  showCode = true,
): void {
  set((state) => {
    const items = update(state.items);
    if (items === state.items) return state;
    const next = { ...state, items };
    return showCode && state.activeTab !== "code"
      ? requestTabFocus(next, "code")
      : next;
  });
}

/** Next (1) or previous (-1) file or snippet in the Code tab. */
export function itemStep(dir: 1 | -1): void {
  withItems((items) => stepItem(items, dir));
}

/** Newer (1) or older (-1) version of the shown file or snippet. */
export function versionStep(dir: 1 | -1): void {
  withItems((items) => stepVersion(items, dir));
}

export function selectItem(key: string): void {
  withItems((items) => selectItemIn(items, key), false);
}

export function selectVersion(key: string, index: number): void {
  withItems((items) => selectVersionIn(items, key, index), false);
}

/** A `board.snapshot`: the server's full board list (a restore refills it). */
export function applyBoardSnapshot(
  payload: BoardSnapshotPayload | undefined,
): void {
  set((state) => {
    const board = applySnapshot(state.board, payload);
    const restored = pendingBoardRestore;
    pendingBoardRestore = false;
    // A restore is a deliberate jump back to a topic; a snapshot of the board
    // already shown is not. Neither steals focus from another tab otherwise.
    const focus = restored
      ? activeBoard(board) !== null
      : shouldFocusDesign(state.board, board);
    const next = {
      ...state,
      board,
      panelCleared:
        String(payload?.active ?? "").trim().length > 0
          ? false
          : state.panelCleared,
    };
    return focus ? requestTabFocus(next, "design") : next;
  });
}

/** A `board.ops` batch: incremental edits to one board. */
export function applyBoardOps(payload: BoardOpsPayload | undefined): void {
  const ops = Array.isArray(payload?.ops) ? payload.ops : [];
  const newBoard = ops.some(
    (op) => (op as { op?: unknown })?.op === "new_board",
  );
  set((state) => {
    const board = applyOps(state.board, payload);
    const next = {
      ...state,
      board,
      panelCleared: newBoard ? false : state.panelCleared,
    };
    return shouldFocusDesign(state.board, board, newBoard)
      ? requestTabFocus(next, "design")
      : next;
  });
}

/** A `board.active`: the server made a board current (new topic or restore). */
export function applyBoardActive(
  payload: { board?: string } | undefined,
): void {
  const boardId = String(payload?.board ?? "");
  // A restore that answers with an activation needs no later snapshot hint.
  pendingBoardRestore = false;
  set((state) => {
    const board = applyActive(state.board, boardId);
    const next = {
      ...state,
      board,
      panelCleared: boardId.trim() ? false : state.panelCleared,
    };
    return shouldFocusDesign(state.board, board)
      ? requestTabFocus(next, "design")
      : next;
  });
}

/** A `window.start`: a new primary answer begins, so show its tab. */
export function applyWindowStart(payload: WindowPayload | undefined): void {
  const title = String(payload?.title ?? "").trim();
  const name = windowFocusTab(payload?.view, payload?.tab);
  const turnId = String(payload?.turnId ?? "");
  // A restore that answers with an answer (not a board) sets no board hint.
  pendingBoardRestore = false;
  set((s) => {
    const next = {
      ...s,
      topicText: title || s.topicText,
      panelCleared: false,
      tabs: {
        ...s.tabs,
        [name]: {
          ...s.tabs[name],
          streamed: "",
          loading: true,
          turnId,
          source: turnId ? (s.memoryByTurn[turnId] ?? null) : null,
          lowConfidence: false,
        },
      },
    };
    return requestTabFocus(next, name);
  });
}

/** A `window.delta`: streaming text for the tab its view names. */
export function applyWindowDelta(payload: WindowPayload | undefined): void {
  if (!payload) return;
  const name = windowFocusTab(payload.view, payload.tab);
  const delta = payload.delta ? String(payload.delta) : "";
  if (!delta) return;
  const turnId = String(payload?.metadata?.turnId ?? "");
  set((s) => {
    const tab = s.tabs[name];
    return {
      ...s,
      panelCleared: false,
      tabs: {
        ...s.tabs,
        [name]: {
          ...tab,
          streamed: (payload.first ? "" : tab.streamed) + delta,
          loading: true,
          turnId: turnId || tab.turnId,
          source: turnId ? (s.memoryByTurn[turnId] ?? null) : tab.source,
        },
      },
    };
  });
}

/** A `display-llm-response` (`window.done`): the answer's final markdown. */
export function applyWindowResponse(payload: WindowPayload | undefined): void {
  if (!payload) return;
  const name = windowFocusTab(payload.view, payload.tab);
  const turnId = String(payload?.metadata?.turnId ?? "");
  set((s) => {
    const tab = s.tabs[name];
    const stripped = stripUnsureMarker(
      payload.content ? String(payload.content) : tab.streamed,
    );
    let content = stripped.text;
    const lowConfidence = isLowConfidence(payload.confidence, stripped.low);
    const paged = content.match(
      /^((?:[^\n]*›[^\n]*\n\n)?)([^\n]+?)\s+\((\d+)\/(\d+)\)\s*\n/,
    );
    const titles = paged ? paged[2].split(" · ") : [];
    let sections: string[] = [];
    let section = 0;
    if (paged && titles.length === Number(paged[4])) {
      sections = titles.map((title) => title.replace(/\*\*/g, ""));
      section = Number(paged[3]) - 1;
      content = paged[1] + content.slice(paged[0].length).replace(/^\n+/, "");
    }
    const isError = Boolean(
      (payload.metadata as { isError?: unknown } | undefined)?.isError,
    );
    const view = String(payload.view ?? "").trim().toLowerCase();
    // A code answer is only what goes on screen: each named block is an item,
    // and a block that comes back changed becomes its next version.
    const items =
      view === "code" && !isError
        ? applyParsed(s.items, extractItems(content), Date.now())
        : s.items;
    return {
      ...s,
      panelCleared: false,
      items,
      tabs: {
        ...s.tabs,
        [name]: {
          content,
          streamed: "",
          loading: false,
          sections,
          section,
          turnId: turnId || tab.turnId,
          source: turnId ? (s.memoryByTurn[turnId] ?? null) : tab.source,
          lowConfidence,
        },
      },
    };
  });
}

// ── Event wiring ───────────────────────────────────────────────────────────

let wired = false;

/** Subscribe to every overlay event. Idempotent; returns a cleanup. */
export function initOverlay(): () => void {
  if (wired) return () => {};
  wired = true;
  const unsubscribers: (() => void)[] = [];
  const add = <T>(name: string, handler: (payload: T) => void) => {
    void listen<T>(name, handler).then((off) => unsubscribers.push(off));
  };

  add("overlay-state", (payload: OverlayState) => applyState(payload));
  add(
    "route-changed",
    (payload: { route?: string; section?: string | null }) => {
      if (!payload?.route) return;
      applyRoute(String(payload.route), payload.section ?? null, {
        push: true,
      });
    },
  );
  add("overlay-cycle-tab", () => cycleTab());
  add("overlay-command", (payload: { name?: string }) =>
    runCommand(payload?.name),
  );
  add("memory-used", (payload: MemoryUsedPayload) => applyMemoryUsed(payload));
  add("board-snapshot", (payload: BoardSnapshotPayload) =>
    applyBoardSnapshot(payload),
  );
  add("board-ops", (payload: BoardOpsPayload) => applyBoardOps(payload));
  add("board-active", (payload: { board?: string }) =>
    applyBoardActive(payload),
  );
  add("coach-note", (payload: CoachNotePayload) =>
    applyCoachNoteFrame(payload),
  );
  add("coach-resolved", (payload: { id?: string }) => {
    set((state) => ({
      ...state,
      coachNotes: applyCoachResolved(
        state.coachNotes,
        String(payload?.id ?? ""),
      ),
      coachReviewAt: Date.now(),
    }));
  });
  add("panel-history", (payload: { items?: unknown }) => {
    set((state) => ({
      ...state,
      panelHistory: applyPanelHistory(state.panelHistory, payload),
    }));
  });
  add("panel-clear", () => {
    // C15 §1: the topic judge archived the panel and started a new topic. The
    // left panel (tabs, coach notes, project filter) is cleared; the boards
    // stay known and the archive stays available under "Earlier".
    pendingBoardRestore = false;
    set((state) => ({
      ...state,
      tabs: emptyTabs(),
      coachNotes: [],
      selectedFile: "",
      selectedFileAt: 0,
      coachReviewAt: 0,
      panelCleared: true,
      focusTab: null,
      pendingFocus: "",
      // C15 §1: archiving a board makes no board active, but the boards stay
      // in the list (the Earlier menu restores one).
      board: { ...state.board, active: "" },
    }));
    clearFocusClasses();
  });
  add("project-files", (payload: unknown) => applyProjectFiles(payload));
  add("project-active-file", (payload: unknown) =>
    applyProjectActiveFile(payload),
  );
  add("camera-state", (payload: { state?: string; message?: string }) => {
    const phase = String(payload?.state ?? "");
    const message = String(payload?.message ?? "");
    set((state) => {
      if (phase === "started")
        return { ...state, cameraBusy: true, cameraError: null };
      if (phase === "done") return { ...state, cameraBusy: false };
      if (phase === "failed") {
        return {
          ...state,
          cameraBusy: false,
          cameraError: message || "The screenshot failed.",
        };
      }
      return state;
    });
  });
  add("meeting-mode", (payload: { mode?: string }) => {
    const state = overlayStore.peek();
    if (!payload?.mode || !state.overlay.meeting) return;
    set((s) => ({
      ...s,
      overlay: {
        ...s.overlay,
        meeting: {
          ...s.overlay.meeting!,
          mode: payload.mode as "notes" | "assist",
        },
      },
    }));
    applyMeetingMode();
  });
  add("mode-notes", (payload: { message?: string }) =>
    showModeToast(payload?.message),
  );
  add("panel-opacity", (payload: { alpha?: number }) => {
    const value = Number(payload?.alpha);
    if (!Number.isFinite(value)) return;
    set((s) => ({ ...s, opacity: value }));
  });
  add("llm-scroll", (payload: ScrollPayload) => scrollCurrent(payload));
  add("llm-focus", (payload: FocusPayload) =>
    focusLLMNode(payload?.node ?? ""),
  );
  add("transcription-received", (payload: TranscriptPayload) => {
    if (!payload) return;
    upsertTurn(payload.turn_id ?? "", payload.text ?? "", false);
  });
  add("transcript-partial", (payload: TranscriptPayload) => {
    if (!payload) return;
    upsertTurn(payload.turn_id ?? "", payload.text ?? "", true);
  });
  add("transcription-llm-response-start", (payload: LlmStartPayload) => {
    const turnId = String(payload?.messageId ?? "");
    set((s) => ({
      ...s,
      say: {
        ...s.say,
        live: false,
        buffer: "",
        turnId: turnId || s.say.turnId,
        source: turnId ? (s.memoryByTurn[turnId] ?? null) : null,
        lowConfidence: false,
      },
      sayError: null,
    }));
  });
  add("transcription-llm-response-chunk", (payload: LlmChunkPayload) => {
    const delta = payload?.delta ? String(payload.delta) : "";
    if (!delta) return;
    const turnId = String(payload?.messageId ?? "");
    set((s) => ({
      ...s,
      say: {
        final: s.say.live ? s.say.final : "",
        buffer: s.say.buffer + delta,
        live: true,
        turnId: turnId || s.say.turnId,
        source: turnId ? (s.memoryByTurn[turnId] ?? null) : s.say.source,
        lowConfidence: false,
      },
      sayError: null,
    }));
  });
  add("transcription-llm-response", (payload: LlmResponsePayload) => {
    const turnId = String(payload?.messageId ?? "");
    const stripped = stripUnsureMarker(
      payload?.response ? String(payload.response) : "",
    );
    set((s) => {
      // What the reader already sees (the buffer, minus any marker). If the
      // final text matches it, keep that exact text so the blocks already shown
      // are not re-rendered; only replace when the answer really differs.
      const shown = stripUnsureMarker(s.say.buffer).text;
      const same =
        s.say.live &&
        normalizeWhitespace(shown) === normalizeWhitespace(stripped.text);
      return {
        ...s,
        say: {
          final: same ? shown : stripped.text,
          buffer: "",
          live: false,
          turnId: turnId || s.say.turnId,
          source: turnId ? (s.memoryByTurn[turnId] ?? null) : s.say.source,
          lowConfidence: isLowConfidence(payload?.confidence, stripped.low),
        },
        sayError: null,
      };
    });
  });
  add("script-error", (payload: { message?: string }) => {
    const message = payload?.message
      ? String(payload.message)
      : "The answer failed.";
    set((s) => ({ ...s, sayError: message }));
  });
  add("topic", (payload: { title?: string }) => {
    const title = String(payload?.title ?? "").trim();
    if (!title) return;
    set((s) => ({ ...s, meetingTopic: title, topicText: title }));
  });
  add("window-start", (payload: WindowPayload) => applyWindowStart(payload));
  add("window-delta", (payload: WindowPayload) => applyWindowDelta(payload));
  add("display-llm-response", (payload: WindowPayload) =>
    applyWindowResponse(payload),
  );
  add("session-cleared", () => resetSession());
  add("toast", (payload: { message?: string }) => {
    const message = payload?.message ?? "";
    set((s) => ({ ...s, toast: message }));
    window.setTimeout(() => {
      set((s) => (s.toast === message ? { ...s, toast: null } : s));
    }, 2500);
  });
  add("overlay-activity", (payload: { active?: boolean }) => {
    const state = overlayStore.peek();
    const live = state.route === "meeting" && !state.meetingReadOnly;
    set((s) => ({ ...s, active: live && Boolean(payload?.active) }));
  });
  add("reveal-section", (payload: { section?: string }) => {
    const state = overlayStore.peek();
    if (payload?.section && state.route === "settings") {
      set((s) => ({
        ...s,
        currentSection: payload.section!,
        reveal: {
          section: payload.section!,
          nonce: (s.reveal?.nonce ?? 0) + 1,
        },
      }));
    }
  });
  add("meetings-changed", () => {
    if (overlayStore.peek().route === "home") void loadMeetings();
  });

  return () => {
    wired = false;
    for (const off of unsubscribers) off();
  };
}

/** Load the initial state and start the event stream. */
export function bootOverlay(): void {
  initOverlay();
  void invokeLogged<OverlayState>("overlay_state")
    .then(applyState)
    .catch((error) =>
      console.warn("[overlay] could not load the state", error),
    );
}

export { applyRoute };
export type { Card };
