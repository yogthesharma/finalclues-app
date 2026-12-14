import {
  Check,
  ChevronRight,
  Copy,
  ExternalLink,
  FileCode2,
  Folder,
  FolderOpen,
  FolderTree,
  Terminal,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { copyToClipboard } from "../lib/bridge";
import { cn } from "../lib/cn";
import {
  extractCommands,
  projectBasename,
  projectHighlights,
  resolveTreePath,
  type ProjectHighlight,
  type ProjectTreeNode,
} from "../lib/project";
import { track } from "../lib/sentry";
import {
  clearSelectedFile,
  selectFile,
  tabText,
  useOverlay,
} from "../state/overlay";
import { loadProjectTree, openProjectFile, useProject } from "../state/project";
import { ProjectFilePreview } from "./ProjectFilePreview";

function indent(depth: number): React.CSSProperties {
  return { paddingLeft: `${4 + depth * 10}px` };
}

function TreeBranch({
  node,
  depth,
  collapsed,
  onToggle,
  activeFile,
  activeLine,
  selectedFile,
  highlights,
  onSelect,
}: {
  node: ProjectTreeNode;
  depth: number;
  collapsed: Set<string>;
  onToggle: (path: string) => void;
  activeFile: string;
  activeLine: number;
  selectedFile: string;
  highlights: Record<string, ProjectHighlight>;
  onSelect: (path: string) => void;
}): React.ReactElement {
  if (node.dir) {
    const closed = collapsed.has(node.path);
    const Icon = closed ? Folder : FolderOpen;
    return (
      <li>
        <button
          type="button"
          aria-expanded={!closed}
          onClick={() => onToggle(node.path)}
          style={indent(depth)}
          className="project-tree-row flex min-h-7 w-full items-center gap-1 rounded-[6px] py-0.5 text-left text-xs text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
        >
          <ChevronRight
            size={11}
            strokeWidth={1.75}
            aria-hidden="true"
            className={cn(
              "shrink-0 transition-transform",
              !closed && "rotate-90",
            )}
          />
          <Icon
            size={12}
            strokeWidth={1.75}
            aria-hidden="true"
            className="shrink-0"
          />
          <span className="truncate font-medium">{node.name}</span>
        </button>
        {!closed && (
          <ul role="group" className="m-0 list-none p-0">
            {node.children.map((child) => (
              <TreeBranch
                key={child.path}
                node={child}
                depth={depth + 1}
                collapsed={collapsed}
                onToggle={onToggle}
                activeFile={activeFile}
                activeLine={activeLine}
                selectedFile={selectedFile}
                highlights={highlights}
                onSelect={onSelect}
              />
            ))}
          </ul>
        )}
      </li>
    );
  }

  const highlight = highlights[node.path];
  const active = activeFile !== "" && activeFile === node.path;
  const selected = selectedFile === node.path;
  return (
    <li>
      <div
        style={indent(depth)}
        className={cn(
          "project-tree-row flex min-h-7 items-start gap-1 rounded-[6px]",
          selected && "surface-primary",
        )}
      >
        <button
          type="button"
          aria-pressed={selected}
          aria-label={`${node.path}${highlight ? `: ${highlight.reason}` : ""}`}
          data-tooltip={
            highlight
              ? `${node.path}${highlight.line ? `:${highlight.line}` : ""} — ${highlight.reason}`
              : node.path
          }
          onClick={() => onSelect(node.path)}
          className={cn(
            "project-file flex min-h-7 min-w-0 flex-1 flex-col justify-center rounded-[6px] py-0.5 text-left text-xs text-muted-foreground hover:bg-foreground/6 hover:text-foreground",
            highlight && "project-file-highlight text-foreground",
          )}
        >
          <span className="flex min-w-0 items-center gap-1">
            <FileCode2
              size={12}
              strokeWidth={1.75}
              aria-hidden="true"
              className="shrink-0"
            />
            <span className="truncate">{projectBasename(node.path)}</span>
            {active && (
              <span
                className="size-1.5 shrink-0 rounded-full bg-primary"
                aria-label="Open in the editor"
                data-tooltip="Open in the editor"
              />
            )}
            {highlight && highlight.line > 0 && (
              <span className="shrink-0 font-mono text-[10px] text-muted-foreground">
                L{highlight.line}
              </span>
            )}
          </span>
          {highlight && highlight.reason && (
            <span className="block max-w-full truncate pl-[16px] text-[10px] text-muted-foreground">
              {highlight.reason}
            </span>
          )}
        </button>
        {(highlight || active || selected) && (
          <button
            type="button"
            aria-label={`Open ${node.path} in the editor`}
            data-tooltip="Open in the editor"
            onClick={() =>
              openProjectFile(
                node.path,
                highlight?.line ?? (active ? activeLine : 0),
              )
            }
            className="inline-flex size-7 shrink-0 items-center justify-center rounded-[6px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
          >
            <ExternalLink size={12} strokeWidth={1.75} aria-hidden="true" />
          </button>
        )}
      </div>
    </li>
  );
}

/**
 * The Code tab's project view (C15 §3): the folder tree from the synced file
 * list, highlights for files named in notes and the answer, an editor Open
 * action and the commands strip. Nothing is ever written; Open only asks the
 * detected editor to show a file.
 */
export function ProjectPanel(): React.ReactElement | null {
  const shared = useOverlay((s) => s.overlay.shared);
  const sharedName = shared?.name ?? "";
  const notes = useOverlay((s) => s.coachNotes);
  const codeText = useOverlay((s) => tabText(s.tabs.code));
  const sayText = useOverlay((s) => (s.say.live ? s.say.buffer : s.say.final));
  const selectedFile = useOverlay((s) => s.selectedFile);
  const project = useProject();
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [copied, setCopied] = useState("");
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
      ),
    [project.files, notes, codeText, sayText],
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
    return extractCommands(sources).slice(0, 12);
  }, [notes, codeText, sayText]);

  // The lines the preview marks: every note line for the file plus the
  // answer/note highlight's line, deduped and ascending.
  const previewLines = useMemo(() => {
    if (!selectedFile) return [];
    const found = notes
      .filter(
        (note) =>
          note.path &&
          resolveTreePath(note.path, project.files) === selectedFile,
      )
      .map((note) => note.line)
      .filter((line) => line > 0);
    const highlightLine = highlights[selectedFile]?.line ?? 0;
    if (highlightLine > 0) found.push(highlightLine);
    return Array.from(new Set(found)).sort((left, right) => left - right);
  }, [notes, selectedFile, highlights, project.files]);

  if (!shared) return null;

  const toggle = (path: string) => {
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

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

  return (
    <section
      aria-label="Project"
      className="project-panel flex min-w-0 flex-col gap-2 rounded-[10px] border border-border p-2"
    >
      <div className="flex items-center gap-1 text-[11px] font-semibold tracking-[0.04em] uppercase text-muted-foreground">
        <FolderTree size={13} strokeWidth={1.75} aria-hidden="true" />
        <span className="truncate">{project.name || shared.name}</span>
        <span className="ml-auto shrink-0 text-[10px] font-normal normal-case">
          {project.files.length} {project.files.length === 1 ? "file" : "files"}
        </span>
      </div>

      {!project.loaded ? (
        <p className="m-0 text-xs text-muted-foreground">
          Reading the project…
        </p>
      ) : project.files.length === 0 ? (
        <p className="m-0 text-xs text-muted-foreground">
          No source files are shared yet. They appear after the next scan.
        </p>
      ) : (
        <ul
          role="tree"
          aria-label="Project files"
          className="m-0 max-h-[168px] list-none overflow-y-auto p-0"
        >
          {project.tree.map((node) => (
            <TreeBranch
              key={node.path}
              node={node}
              depth={0}
              collapsed={collapsed}
              onToggle={toggle}
              activeFile={project.activeFile}
              activeLine={project.activeLine}
              selectedFile={selectedFile}
              highlights={highlights}
              onSelect={selectFile}
            />
          ))}
        </ul>
      )}

      {selectedFile && (
        <ProjectFilePreview
          path={selectedFile}
          lines={previewLines}
          revision={project.revision}
          onClose={clearSelectedFile}
        />
      )}

      {commands.length > 0 && !selectedFile && (
        <div className="flex flex-col gap-1 border-t border-border pt-1.5">
          <p className="m-0 flex items-center gap-1 text-[11px] font-semibold tracking-[0.04em] uppercase text-muted-foreground">
            <Terminal size={12} strokeWidth={1.75} aria-hidden="true" />
            Commands
          </p>
          {commands.map((item) => (
            <div
              key={item.command}
              className="command-row flex min-h-7 items-center gap-1 rounded-[6px] px-1"
            >
              <code
                className="min-w-0 flex-1 truncate font-mono text-[11px] text-foreground"
                data-tooltip={item.command}
              >
                {item.command}
              </code>
              <button
                type="button"
                aria-label={`Copy ${item.command}`}
                data-tooltip="Copy"
                onClick={() => copy(item.command)}
                className="inline-flex size-7 shrink-0 items-center justify-center rounded-[6px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
              >
                {copied === item.command ? (
                  <Check
                    size={12}
                    strokeWidth={1.75}
                    aria-hidden="true"
                    className="text-primary"
                  />
                ) : (
                  <Copy size={12} strokeWidth={1.75} aria-hidden="true" />
                )}
              </button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
