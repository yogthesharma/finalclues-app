import { Check, Copy, FolderTree, PanelLeftClose, PanelLeftOpen, Terminal } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { copyToClipboard } from "../lib/bridge";
import {
  autoSelectCandidate,
  autoSelectTarget,
  coachStatusLine,
  extractSuggestedChanges,
  splitCoachNotes,
  treeStatuses,
} from "../lib/codeTab";
import { cn } from "../lib/cn";
import {
  extractCommands,
  projectHighlights,
  type ProjectHighlight,
} from "../lib/project";
import { track } from "../lib/sentry";
import {
  autoSelectFile,
  clearSelectedFile,
  selectFile,
  tabText,
  useOverlay,
} from "../state/overlay";
import { loadProjectTree, useProject } from "../state/project";
import { CodeNotesRail } from "./code/CodeNotesRail";
import { CodeTree } from "./code/CodeTree";
import { ProjectFilePreview } from "./ProjectFilePreview";

/**
 * The Code tab's project workspace (C15 §3), only while a folder is shared.
 *
 * A compact IDE: the file tree on the left (changed / coach-named / open-note
 * markers), the selected file filling the rest, and the commands and coach
 * status on a single strip above. Notes that name a file live inline under
 * their line; only the pathless ones and the resolved "Done" group sit at the
 * bottom. The answer prose is not rendered here: the Say panel already has it.
 */
export function ProjectPanel(): React.ReactElement | null {
  const shared = useOverlay((s) => s.overlay.shared);
  const sharedName = shared?.name ?? "";
  const notes = useOverlay((s) => s.coachNotes);
  const codeText = useOverlay((s) => tabText(s.tabs.code));
  const sayText = useOverlay((s) => (s.say.live ? s.say.buffer : s.say.final));
  const selectedFile = useOverlay((s) => s.selectedFile);
  const selectedFileAt = useOverlay((s) => s.selectedFileAt);
  const coachReviewAt = useOverlay((s) => s.coachReviewAt);
  const project = useProject();
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [copied, setCopied] = useState("");
  const [now, setNow] = useState(() => Date.now());
  const reported = useRef("");
  const loadedProject = useRef("");

  useEffect(() => {
    if (!shared) return;
    if (loadedProject.current === shared.name) return;
    loadedProject.current = shared.name;
    void loadProjectTree();
  }, [shared, sharedName]);

  useEffect(() => {
    if (!project.active || !project.root) return;
    if (reported.current === project.root) return;
    reported.current = project.root;
    track("project_tree_opened");
  }, [project.active, project.root]);

  // A file that the last scan no longer shares must not stay in the viewer.
  useEffect(() => {
    if (!project.loaded || !selectedFile) return;
    if (project.files.includes(selectedFile)) return;
    clearSelectedFile();
  }, [project.loaded, project.files, selectedFile]);

  // Keep "last review 12 s ago" live without re-rendering for nothing.
  useEffect(() => {
    if (!coachReviewAt) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [coachReviewAt]);

  const highlights = useMemo(
    () =>
      projectHighlights(
        project.files,
        notes.map((note) => ({
          path: note.path,
          line: note.line,
          title: note.title,
        })),
        `${codeText}\n${sayText}`,
      ) as Record<string, ProjectHighlight>,
    [project.files, notes, codeText, sayText],
  );

  const statuses = useMemo(
    () => treeStatuses(project.files, project.changed, highlights, notes),
    [project.files, project.changed, highlights, notes],
  );

  const split = useMemo(
    () => splitCoachNotes(notes, project.files),
    [notes, project.files],
  );

  const suggestions = useMemo(
    () =>
      project.files.length
        ? extractSuggestedChanges(codeText, project.files)
        : [],
    [codeText, project.files],
  );

  const commands = useMemo(() => {
    const sources = [
      ...notes.map((note) => ({
        text: note.markdown,
        source: "note" as const,
      })),
      { text: codeText, source: "answer" as const },
      { text: sayText, source: "answer" as const },
    ];
    return extractCommands(sources).slice(0, 6);
  }, [notes, codeText, sayText]);

  // The lines the viewer marks: every open note line for the file plus the
  // answer/note highlight's line, deduped and ascending.
  const previewLines = useMemo(() => {
    if (!selectedFile) return [];
    const found = (split.byFile[selectedFile] ?? [])
      .map((note) => note.line)
      .filter((line) => line > 0);
    const highlightLine = highlights[selectedFile]?.line ?? 0;
    if (highlightLine > 0) found.push(highlightLine);
    return Array.from(new Set(found)).sort((left, right) => left - right);
  }, [selectedFile, split.byFile, highlights]);

  const fileSuggestions = useMemo(
    () => suggestions.filter((change) => change.path === selectedFile),
    [suggestions, selectedFile],
  );

  // Auto-open the file the coach just pointed at, unless the reader picked
  // one in the last 20 s. With nothing selected, the newest note or the most
  // recently changed file opens first.
  const candidate = useMemo(
    () => autoSelectCandidate(notes, project.changed, highlights, project.files),
    [notes, project.changed, highlights, project.files],
  );
  useEffect(() => {
    const target = autoSelectTarget({
      candidate,
      selectedFile,
      selectedAt: selectedFileAt,
      now: Date.now(),
    });
    if (target) autoSelectFile(target);
  }, [candidate, selectedFile, selectedFileAt]);

  if (!shared) return null;

  const copy = (command: string) => {
    void copyToClipboard(command).then((ok) => {
      if (!ok) return;
      setCopied(command);
      window.setTimeout(
        () => setCopied((value) => (value === command ? "" : value)),
        1200,
      );
    });
  };

  const status = coachStatusLine({
    watching: true,
    changedCount: project.changed.length,
    lastReviewAt: coachReviewAt,
    now,
  });

  return (
    <section
      aria-label="Code workspace"
      data-no-drag
      className="project-panel code-tab flex min-w-0 flex-col gap-2 p-2"
    >
      <div className="code-strip flex min-h-7 min-w-0 items-center gap-2">
        {commands.length > 0 && (
          <div
            data-scroll
            className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto"
          >
            <Terminal
              size={12}
              strokeWidth={1.75}
              aria-hidden="true"
              className="shrink-0 text-muted-foreground"
            />
            {commands.map((item) => (
              <button
                key={item.command}
                type="button"
                aria-label={`Copy ${item.command}`}
                data-tooltip={item.command}
                onClick={() => copy(item.command)}
                className="command-chip inline-flex min-h-7 min-w-0 shrink-0 items-center gap-1 rounded-[6px] border border-border px-2 font-mono text-sm text-foreground hover:bg-foreground/6"
              >
                <span className="max-w-[180px] truncate">{item.command}</span>
                {copied === item.command ? (
                  <Check
                    size={12}
                    strokeWidth={1.75}
                    aria-hidden="true"
                    className="shrink-0 text-primary"
                  />
                ) : (
                  <Copy
                    size={12}
                    strokeWidth={1.75}
                    aria-hidden="true"
                    className="shrink-0 text-muted-foreground"
                  />
                )}
              </button>
            ))}
          </div>
        )}
        <p
          className={cn(
            "m-0 truncate text-base text-muted-foreground",
            commands.length > 0 ? "max-w-[55%] shrink-0" : "min-w-0 flex-1",
          )}
        >
          {status}
        </p>
      </div>

      <div className="flex min-h-0 flex-1 gap-2">
        <div
          className={cn(
            "code-sidebar flex shrink-0 flex-col overflow-hidden rounded-[6px] border border-border",
            sidebarOpen ? "w-[200px]" : "w-8",
          )}
        >
          <div
            className={cn(
              "flex min-h-8 shrink-0 items-center gap-1 border-b border-border",
              sidebarOpen ? "px-1.5" : "justify-center p-0",
            )}
          >
            {sidebarOpen && (
              <>
                <FolderTree
                  size={12}
                  strokeWidth={1.75}
                  aria-hidden="true"
                  className="shrink-0 text-muted-foreground"
                />
                <span className="min-w-0 flex-1 truncate text-base font-medium text-foreground">
                  {project.name || shared.name}
                </span>
                <span
                  className="shrink-0 text-sm text-muted-foreground"
                  data-tooltip={`${project.files.length} file${project.files.length === 1 ? "" : "s"}`}
                  aria-label={`${project.files.length} file${project.files.length === 1 ? "" : "s"}`}
                >
                  {project.files.length}
                </span>
              </>
            )}
            <button
              type="button"
              aria-label={sidebarOpen ? "Collapse the file tree" : "Expand the file tree"}
              aria-expanded={sidebarOpen}
              data-tooltip={sidebarOpen ? "Collapse" : "Expand"}
              onClick={() => setSidebarOpen((open) => !open)}
              className={cn(
                "inline-flex size-7 shrink-0 items-center justify-center rounded-[4px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground",
                sidebarOpen && "ml-auto",
              )}
            >
              {sidebarOpen ? (
                <PanelLeftClose size={13} strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <PanelLeftOpen size={13} strokeWidth={1.75} aria-hidden="true" />
              )}
            </button>
          </div>
          {sidebarOpen && (
            <div className="flex min-h-0 flex-1 flex-col p-1">
              {!project.loaded ? (
                <p className="m-0 px-1 py-1 text-base text-muted-foreground">
                  Reading the project…
                </p>
              ) : project.files.length === 0 ? (
                <p className="m-0 px-1 py-1 text-base text-muted-foreground">
                  No source files are shared yet. They appear after the next scan.
                </p>
              ) : (
                <CodeTree
                  tree={project.tree}
                  changed={project.changed}
                  highlights={highlights}
                  statuses={statuses}
                  selectedFile={selectedFile}
                  onSelect={selectFile}
                />
              )}
            </div>
          )}
        </div>

        <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
          {selectedFile ? (
            <ProjectFilePreview
              path={selectedFile}
              lines={previewLines}
              revision={project.revision}
              notes={split.byFile[selectedFile] ?? []}
              suggestions={fileSuggestions}
            />
          ) : (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1 rounded-[6px] border border-dashed border-border p-4 text-center">
              <p className="m-0 text-base font-medium text-foreground">
                Select a file
              </p>
              <p className="m-0 text-sm text-muted-foreground">
                Changed and highlighted files open on their own.
              </p>
            </div>
          )}
          <CodeNotesRail split={split} />
        </div>
      </div>
    </section>
  );
}
