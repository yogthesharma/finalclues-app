import { Code, Network, NotebookText, TriangleAlert } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import { invoke } from "../lib/bridge";
import { codeTabMode } from "../lib/codeTab";
import { cn } from "../lib/cn";
import { prettyKeys } from "../lib/pretty";
import {
  applyPendingFocus,
  closeSaveFolder,
  isNotesMode,
  liveMeeting,
  NEAR_BOTTOM_PX,
  overlayPage,
  releaseAskFocus,
  requestAskFocus,
  saveAsFolder,
  saveFolderStore,
  setActiveTab,
  showModeToast,
  submitQuestion,
  tabHasContent,
  tabText,
  TABS,
  useOverlay,
  type TabName,
} from "../state/overlay";
import { Button } from "./ui/Button";
import { Input } from "./ui/Input";
import { SegmentedControl } from "./ui/SegmentedControl";
import { Tabs } from "./ui/Tabs";
import { AnswerSourceLine } from "./AnswerSourceLine";
import { CoachNotes } from "./CoachNotes";
import { DesignBoard } from "./DesignBoard";
import { ItemsPanel } from "./ItemsPanel";
import { EarlierMenu } from "./PanelHistory";
import { ProjectPanel } from "./ProjectPanel";
import { StreamingMarkdown } from "./StreamingMarkdown";
import { VisuallyHidden } from "./VisuallyHidden";

const TAB_HINTS: Record<TabName, string> = {
  design: "Flowcharts and diagrams appear here.",
  code: "Code answers and project files appear here.",
  notes: "Notes, interview answers and stories appear here.",
};

const TAB_ICONS: Record<TabName, typeof Network> = {
  design: Network,
  code: Code,
  notes: NotebookText,
};

/**
 * The details keep one readable size. They used to shrink to avoid scrolling,
 * down to 10px; now they scroll instead (the scroll shortcuts move them).
 */
function useFixedDetailSize(deps: unknown[]): void {
  useLayoutEffect(() => {
    document
      .querySelectorAll<HTMLElement>(".tab-panel:not([hidden])")
      .forEach((box) => box.style.setProperty("--detail-size", "13px"));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
}

const CODE_VIEWS = ["Answer", "Project"];

function SaveFolderPanel(): React.ReactElement | null {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const meeting = useOverlay((s) => s.overlay.meeting);

  useEffect(() => {
    const unsubscribe = saveFolderStore.subscribe(() => {
      const next = saveFolderStore.get().open;
      setOpen(next);
      if (next) {
        setName(meeting?.folderName || meeting?.title || "");
        setError(null);
        window.setTimeout(() => {
          inputRef.current?.focus();
          inputRef.current?.select();
        }, 0);
      }
    });
    return unsubscribe;
  }, [meeting]);

  if (!open) return null;

  const save = () => {
    const value = name.trim();
    if (!value) {
      inputRef.current?.focus();
      return;
    }
    void saveAsFolder(value).catch((err) =>
      setError(`Could not save the series: ${err}`),
    );
  };

  return (
    <section
      aria-labelledby="save-folder-title"
      className="save-folder-panel flex shrink-0 flex-col gap-3 rounded-[16px] border border-border p-4 shadow-lg"
    >
      <h2
        id="save-folder-title"
        className="font-heading text-xl leading-tight font-medium"
      >
        Save as series
      </h2>
      <p className="text-sm text-muted-foreground">
        Name this meeting's series. Nothing moves; it becomes visible under
        Series.
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Input
          ref={inputRef}
          value={name}
          placeholder="Series name"
          aria-label="Series name"
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              save();
            } else if (event.key === "Escape") {
              event.preventDefault();
              closeSaveFolder();
            }
          }}
          className="flex-[1_1_160px]"
        />
        <Button variant="primary" onClick={save}>
          Save
        </Button>
        <Button variant="secondary" onClick={closeSaveFolder}>
          Cancel
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
    </section>
  );
}

function HelpPanel(): React.ReactElement | null {
  const open = useOverlay((s) => s.helpOpen);
  const [rows, setRows] = useState<{ keys: string; what: string }[]>([]);

  useEffect(() => {
    if (!open) return;
    void invoke<{ key: string; value: string; description: string }[]>(
      "config_list",
    )
      .then((entries) => {
        setRows(
          entries
            .filter(
              (entry) => entry.key.startsWith("shortcuts.") && entry.value,
            )
            .map((entry) => ({
              keys: prettyKeys(entry.value),
              what: entry.description,
            })),
        );
      })
      .catch(() => {});
  }, [open]);

  if (!open) return null;

  return (
    <section
      aria-label="Keyboard shortcuts"
      className="help-panel flex max-h-[60vh] shrink-0 flex-col overflow-y-auto rounded-[12px] border border-border p-4"
    >
      <p className="text-base font-medium text-foreground">
        Keyboard shortcuts
      </p>
      <div className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1">
        {rows.map((row) => (
          <div
            key={row.keys + row.what}
            className="flex items-center justify-between gap-2 text-sm"
          >
            <span className="text-muted-foreground">{row.what}</span>
            <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded-sm bg-muted px-1 font-mono text-xs font-medium text-muted-foreground">
              {row.keys}
            </kbd>
          </div>
        ))}
      </div>
    </section>
  );
}

function AskBar(): React.ReactElement | null {
  const live = useOverlay((s) => liveMeeting(s));
  const notes = useOverlay((s) => isNotesMode(s));
  const [text, setText] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!live) setText("");
  }, [live]);

  if (!live) return null;

  const placeholder = notes
    ? "Notes mode — switch to Assist to ask"
    : "Ask a question";

  return (
    <form
      className="flex shrink-0 items-center gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        void submitQuestion(text).then((ok) => {
          if (ok) setText("");
        });
      }}
    >
      <VisuallyHidden>
        <label htmlFor="ask-input">Ask a question</label>
      </VisuallyHidden>
      <Input
        id="ask-input"
        ref={inputRef}
        value={text}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(event) => {
          setText(event.target.value);
          if (notes && event.target.value.trim()) showModeToast();
        }}
        onFocus={requestAskFocus}
        onPointerDown={requestAskFocus}
        onBlur={releaseAskFocus}
      />
      <Button variant="secondary" type="submit">
        Ask
      </Button>
    </form>
  );
}

/** The meeting route: the live overlay content, or a saved read-only meeting. */
export function MeetingRoute(): React.ReactElement {
  const state = useOverlay((s) => s);
  const { tabs, activeTab, heard, say, sayError } = state;
  const notes = isNotesMode(state);
  const sayRef = useRef<HTMLDivElement>(null);
  const nearBottom = useRef(true);
  const tabRef = useRef<HTMLDivElement>(null);
  const tabNearBottom = useRef(true);

  const sayText = say.live ? say.buffer : say.final;
  const hasSayText = String(sayText ?? "").trim().length > 0;

  // Auto-scroll the spoken answer while it streams, if the user is near the end.
  useEffect(() => {
    const el = sayRef.current;
    if (!el || !hasSayText) return;
    if (nearBottom.current) el.scrollTop = el.scrollHeight;
  }, [sayText, hasSayText]);

  // The active detail panel streams too; follow it only while near the bottom.
  const activeTabText = tabText(tabs[activeTab]);
  useEffect(() => {
    // A freshly shown panel starts at the top; only follow if it fits there.
    const el = tabRef.current;
    tabNearBottom.current = !el
      ? true
      : el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_BOTTOM_PX;
  }, [activeTab]);
  useEffect(() => {
    const el = tabRef.current;
    if (!el || !activeTabText.trim()) return;
    if (tabNearBottom.current) el.scrollTop = el.scrollHeight;
  }, [activeTabText, activeTab]);

  const boardVisible = tabHasContent(state, "design");
  const anyContent = TABS.some((name) => tabHasContent(state, name));
  const anyLoading = TABS.some((name) => tabs[name].loading && !notes);
  const panelCleared = state.panelCleared;
  const detailVisible =
    anyContent || anyLoading || panelCleared || state.panelHistory.length > 0;
  const showEmptyTopic =
    !anyContent &&
    !anyLoading &&
    (panelCleared || state.panelHistory.length > 0);

  const shownTabs = TABS.filter(
    (name) => tabHasContent(state, name) || (tabs[name].loading && !notes),
  );
  const tabsVisible = shownTabs.length >= 2;
  const projectConnected = Boolean(state.overlay.shared);
  const focusTab = state.focusTab;
  const panelClearedRef = useRef(panelCleared);
  panelClearedRef.current = panelCleared;

  // Content that just started (a new board, a restored board, a new answer)
  // asks for its tab, even when another tab already has content. The request is
  // keyed, so one ask selects one tab and a repeated ask for the same tab does
  // nothing; a cleared panel has nothing to show yet.
  useEffect(() => {
    if (!focusTab) return;
    if (panelClearedRef.current) return;
    setActiveTab(focusTab.name);
  }, [focusTab]);

  // A newly connected project gives the Code tab content even before the first
  // note or answer, so select it when the current tab is suddenly empty. A
  // pending request for another tab always wins, and a loading tab is not
  // empty yet.
  useEffect(() => {
    if (panelCleared) return;
    if (focusTab && focusTab.name !== activeTab) return;
    if (tabs[activeTab].loading) return;
    if (
      TABS.some((name) => tabHasContent(state, name)) &&
      !tabHasContent(state, activeTab)
    ) {
      const first = TABS.find((name) => tabHasContent(state, name));
      if (first) setActiveTab(first);
    }
  }, [state, activeTab, panelCleared, focusTab, tabs]);

  const activeTabState = tabs[activeTab];
  const sections = activeTabState.sections ?? [];
  const sectionVisible = sections.length >= 2;

  useFixedDetailSize([activeTab, tabs, detailVisible]);

  // With a project shared, the Code tab can show the answer's items or the
  // project. Every new item or version brings the Answer view back.
  const hasItems = state.items.items.length > 0;
  const latestItemAt = state.items.items[0]?.updatedAt ?? 0;
  const [codeView, setCodeView] = useState<0 | 1>(0);
  useEffect(() => {
    setCodeView(0);
  }, [latestItemAt, state.items.activeKey]);
  const showItems =
    hasItems &&
    !tabs.code.loading &&
    (!projectConnected || codeView === 0);

  const latest = heard[heard.length - 1];
  const hasHeard = Boolean(latest && String(latest.text ?? "").trim());

  const sayEmptyText = notes
    ? "Notes mode — transcribing. Switch to Assist for live answers."
    : "";

  return (
    <section
      aria-label="Meeting"
      className="route-meeting flex min-h-[220px] flex-col gap-2"
    >
      <SaveFolderPanel />
      <HelpPanel />

      {hasHeard && (
        <section
          aria-labelledby="heard-title"
          className="flex shrink-0 flex-col gap-1"
        >
          <VisuallyHidden>
            <h2 id="heard-title">Heard</h2>
          </VisuallyHidden>
          <div
            id="heard"
            aria-label="Live transcription"
            className="flex h-10 flex-col gap-1 overflow-hidden"
          >
            <p
              className={cn(
                "heard-line m-0 text-base leading-[1.45] text-muted-foreground",
                latest?.partial && "heard-line-partial",
              )}
            >
              {latest?.text}
            </p>
          </div>
        </section>
      )}

      {(hasSayText || sayError || notes) && (
        <section
          aria-labelledby="say-title"
          className="flex shrink-0 flex-col gap-1"
        >
          <VisuallyHidden>
            <h2 id="say-title">Say</h2>
          </VisuallyHidden>
          {hasSayText && (
            <>
              <AnswerSourceLine
                source={say.source}
                lowConfidence={say.lowConfidence}
                className="m-0 shrink-0"
              />
              <StreamingMarkdown
                text={sayText}
                live={say.live}
                withMermaid={!say.live}
                containerRef={sayRef}
                id="say"
                scrollable
                tabIndex={0}
                ariaLabel="Spoken answer"
                onScroll={(event) => {
                  const el = event.currentTarget;
                  nearBottom.current =
                    el.scrollHeight - el.scrollTop - el.clientHeight <
                    NEAR_BOTTOM_PX;
                }}
                className="markdown say-body"
              />
            </>
          )}
          {!hasSayText && notes && (
            <p className="m-0 py-2 text-sm text-muted-foreground">
              {sayEmptyText}
            </p>
          )}
          {sayError && (
            <div
              role="alert"
              className="mt-2 flex shrink-0 items-start gap-2 rounded-[12px] border border-destructive/32 surface-destructive px-3 py-2"
            >
              <span className="shrink-0 text-destructive">
                <TriangleAlert
                  size={16}
                  strokeWidth={1.75}
                  aria-hidden="true"
                />
              </span>
              <div>
                <p className="m-0 text-sm font-semibold text-foreground">
                  {sayError}
                </p>
                <p className="mt-1 text-xs text-muted-foreground">
                  The spoken answer failed; listening continues.
                </p>
              </div>
            </div>
          )}
        </section>
      )}

      <AskBar />

      {detailVisible && (
        <section
          aria-label="Answer details"
          className="flex min-h-[200px] shrink flex-col gap-2 border-t border-border pt-2"
        >
          {(tabsVisible || state.panelHistory.length > 0) && (
            <div className="flex min-h-7 items-center gap-1">
              {tabsVisible && (
                <Tabs
                  ariaLabel="Answer details"
                  value={activeTab}
                  onChange={(value) => setActiveTab(value as TabName)}
                  shortcut={state.overlay.cycleTabsShortcut}
                  className="min-w-0 flex-1"
                  items={TABS.map((name) => {
                    const Icon = TAB_ICONS[name];
                    return {
                      value: name,
                      label: name.charAt(0).toUpperCase() + name.slice(1),
                      icon: (
                        <Icon size={13} strokeWidth={1.75} aria-hidden="true" />
                      ),
                      hidden:
                        !tabHasContent(state, name) &&
                        !(tabs[name].loading && !notes),
                      hasContent:
                        tabHasContent(state, name) && name !== activeTab,
                    };
                  })}
                />
              )}
              <div className="ml-auto shrink-0">
                <EarlierMenu />
              </div>
            </div>
          )}
          {sectionVisible && (
            <SegmentedControl
              ariaLabel="Sections of this answer"
              options={sections}
              value={activeTabState.section}
              onSelect={(index) => {
                const from = activeTabState.section;
                const step = index > from ? 1 : -1;
                for (let i = from; i !== index; i += step) {
                  overlayPage(index > from);
                }
              }}
            />
          )}
          <div className="relative flex min-h-0 flex-col">
            {showEmptyTopic ? (
              <div className="flex min-h-[120px] flex-col items-center justify-center gap-1 rounded-[12px] border border-dashed border-border p-4 text-center">
                <p className="m-0 font-heading text-lg text-foreground">
                  New topic
                </p>
                <p className="m-0 text-sm text-muted-foreground">
                  The last topic was archived. It stays under Earlier.
                </p>
              </div>
            ) : (
              TABS.map((name) => {
                const text = tabText(tabs[name]);
                const tab = tabs[name];
                const visible = name === activeTab;
                if (!visible) return null;
                const hint = tab.loading
                  ? notes
                    ? "Notes mode — transcribing."
                    : "Preparing the answer…"
                  : TAB_HINTS[name];
                const hasText = String(text ?? "").trim().length > 0;
                return (
                  <div
                    key={name}
                    id={`tab-${name}`}
                    role="tabpanel"
                    aria-labelledby={`tab-button-${name}`}
                    data-scroll
                    tabIndex={0}
                    ref={tabRef}
                    onScroll={(event) => {
                      const el = event.currentTarget;
                      tabNearBottom.current =
                        el.scrollHeight - el.scrollTop - el.clientHeight <
                        NEAR_BOTTOM_PX;
                    }}
                    className={cn(
                      "markdown tab-panel min-h-0 rounded-[12px] border border-border leading-[1.45]",
                      name === "design" && boardVisible
                        ? "flex flex-col overflow-hidden p-3"
                        : name === "code" && showItems
                          ? "flex flex-col gap-1.5 overflow-hidden p-2"
                          : name === "code" && projectConnected
                            ? "project-tab flex flex-col overflow-hidden p-0"
                            : "overflow-y-auto p-3",
                    )}
                  >
                    {name === "code" && projectConnected && hasItems && (
                      <SegmentedControl
                        ariaLabel="Code view"
                        options={CODE_VIEWS}
                        value={codeView}
                        onSelect={(index) => setCodeView(index === 1 ? 1 : 0)}
                        className={cn("shrink-0", !showItems && "m-2 mb-0")}
                      />
                    )}
                    {name === "design" && boardVisible ? (
                      <DesignBoard />
                    ) : name === "code" && showItems ? (
                      <ItemsPanel />
                    ) : name === "code" &&
                      codeTabMode(projectConnected, hasText) === "project" ? (
                      <ProjectPanel />
                    ) : name === "code" ? (
                      <div className="flex min-w-0 flex-col gap-2">
                        <CoachNotes />
                        {hasText ? (
                          <>
                            <AnswerSourceLine
                              source={tab.source}
                              lowConfidence={tab.lowConfidence}
                              className="m-0 mb-2"
                            />
                            <StreamingMarkdown
                              text={text}
                              live={Boolean(tab.streamed)}
                              withMermaid={!tab.streamed}
                              onMermaidRendered={applyPendingFocus}
                            />
                          </>
                        ) : !tab.loading && !state.coachNotes.length ? (
                          <p className="m-0 text-sm text-muted-foreground italic">
                            {hint}
                          </p>
                        ) : null}
                      </div>
                    ) : hasText ? (
                      <>
                        <AnswerSourceLine
                          source={tab.source}
                          lowConfidence={tab.lowConfidence}
                          className="m-0 mb-2"
                        />
                        <StreamingMarkdown
                          text={text}
                          live={Boolean(tab.streamed)}
                          withMermaid={!tab.streamed}
                          onMermaidRendered={applyPendingFocus}
                        />
                      </>
                    ) : (
                      <p className="m-0 text-sm text-muted-foreground italic">
                        {hint}
                      </p>
                    )}
                  </div>
                );
              })
            )}
          </div>
        </section>
      )}
    </section>
  );
}
