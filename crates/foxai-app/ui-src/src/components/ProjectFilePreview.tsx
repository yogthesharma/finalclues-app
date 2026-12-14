import { Check, Copy, ExternalLink, FileCode2, Sparkles, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { copyToClipboard } from "../lib/bridge";
import {
  escapeCodeText,
  highlightCode,
  highlightedLines,
} from "../lib/highlight";
import { cn } from "../lib/cn";
import {
  projectFileText,
  type ProjectFileText,
} from "../lib/project";
import type { SuggestedChange } from "../lib/codeTab";
import type { CoachNote } from "../state/coach";
import { openProjectFile } from "../state/project";
import { NoteCallout } from "./code/NoteCallout";

/**
 * How much text the highlighter scans for the preview. The Rust side already
 * caps the text at 200 KiB; that is the same order of magnitude as the file.
 */
const PREVIEW_HIGHLIGHT_LIMIT = 200 * 1024;

function SuggestedChangeBlock({ change }: { change: SuggestedChange }): React.ReactElement {
  const [copied, setCopied] = useState(false);
  const html = useMemo(
    () =>
      highlightCode(change.code, change.language, PREVIEW_HIGHLIGHT_LIMIT) ??
      escapeCodeText(change.code),
    [change.code, change.language],
  );
  const copy = () => {
    void copyToClipboard(change.code).then((ok) => {
      if (!ok) return;
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1200);
    });
  };
  return (
    <details className="code-suggestion group rounded-[6px] border border-border">
      <summary className="flex min-h-7 cursor-default list-none items-center gap-1.5 px-2 py-1 [&::-webkit-details-marker]:hidden">
        <Sparkles size={12} strokeWidth={1.75} aria-hidden="true" className="shrink-0 text-primary" />
        <span className="shrink-0 text-base font-medium text-foreground">Suggested change</span>
        <span className="min-w-0 flex-1 truncate font-mono text-sm text-muted-foreground">
          {change.line > 0 ? `line ${change.line}` : change.language}
        </span>
        <button
          type="button"
          aria-label={copied ? "Copied" : "Copy the suggested change"}
          data-tooltip={copied ? "Copied" : "Copy"}
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            copy();
          }}
          className="inline-flex size-7 shrink-0 items-center justify-center rounded-[4px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
        >
          {copied ? (
            <Check size={12} strokeWidth={1.75} aria-hidden="true" className="text-primary" />
          ) : (
            <Copy size={12} strokeWidth={1.75} aria-hidden="true" />
          )}
        </button>
      </summary>
      <pre className="code-suggestion-code m-0 overflow-x-auto border-t border-border p-2 font-mono text-base leading-[1.5]">
        <code dangerouslySetInnerHTML={{ __html: html || " " }} />
      </pre>
    </details>
  );
}

/**
 * The Code tab's read-only file viewer (C15 §3).
 *
 * The text comes from the scanner's in-memory copy, never a fresh disk read.
 * Agent-marked lines are highlighted, open coach notes sit inline under their
 * line as small callouts, and fences that name the file show as collapsed
 * "Suggested change" blocks. The header carries the path breadcrumb and the
 * editor Open action.
 */
export function ProjectFilePreview({
  path,
  lines,
  revision,
  notes = [],
  suggestions = [],
}: {
  path: string;
  /** Lines the agent's highlights name in this file, ascending and deduped. */
  lines: number[];
  /** Bumped on every project update, so the viewer tracks edits. */
  revision: number;
  /** Open coach notes for this file, in the coach's order. */
  notes?: CoachNote[];
  /** Fenced changes from the answer that name this file. */
  suggestions?: SuggestedChange[];
}): React.ReactElement {
  const [file, setFile] = useState<ProjectFileText | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  // A different file starts empty; a refresh of the same file keeps its text.
  useEffect(() => {
    setFile(null);
  }, [path]);

  useEffect(() => {
    let current = true;
    setLoading(true);
    setError(null);
    void projectFileText(path)
      .then((text) => {
        if (!current) return;
        setFile(text);
        setLoading(false);
      })
      .catch((reason) => {
        if (!current) return;
        setFile(null);
        setError(String(reason));
        setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [path, revision]);

  const rows = useMemo(() => {
    if (!file) return [];
    const highlighted = highlightCode(
      file.text,
      file.language,
      PREVIEW_HIGHLIGHT_LIMIT,
    );
    if (highlighted) return highlightedLines(highlighted);
    const plain = file.text.split("\n");
    if (plain.length > 1 && plain[plain.length - 1] === "") plain.pop();
    return plain.map((line) => escapeCodeText(line));
  }, [file]);

  const marked = useMemo(
    () => new Set(lines.filter((line) => line > 0)),
    [lines],
  );

  const notesByLine = useMemo(() => {
    const grouped = new Map<number, CoachNote[]>();
    for (const note of notes) {
      const line = note.line > 0 ? note.line : 0;
      grouped.set(line, [...(grouped.get(line) ?? []), note]);
    }
    return grouped;
  }, [notes]);

  const firstMarked = lines.find((line) => line > 0) ?? 0;
  const newestNote = notes[0];
  const parts = path.split("/").filter(Boolean);

  // Bring the first marked line into view, a third of the box from the top.
  useEffect(() => {
    const box = scrollRef.current;
    if (!box) return;
    const row = box.querySelector<HTMLElement>("[data-focus-line]");
    if (!row) return;
    box.scrollTop = Math.max(
      0,
      row.offsetTop - Math.floor(box.clientHeight / 3),
    );
    // Only a new file or a new first marked line scrolls: a refresh or a
    // streamed answer must not yank the reader back.
  }, [file?.path, firstMarked]);

  // A new note for this file brings its own line into view, even when an
  // earlier marked line already scrolled the file.
  const newestNoteId = newestNote?.id ?? "";
  const newestNoteLine = newestNote && newestNote.line > 0 ? newestNote.line : 0;
  useEffect(() => {
    const box = scrollRef.current;
    if (!box || !newestNoteId || newestNoteLine === 0) return;
    const row = box.querySelector<HTMLElement>(`[data-line="${newestNoteLine}"]`);
    if (!row) return;
    box.scrollTop = Math.max(
      0,
      row.offsetTop - Math.floor(box.clientHeight / 3),
    );
  }, [file?.path, newestNoteId, newestNoteLine]);

  return (
    <section
      aria-label={`${path} viewer`}
      data-no-drag
      className="code-viewer flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-[8px] border border-border"
    >
      <header className="code-viewer-header flex min-h-8 shrink-0 items-center gap-1.5 border-b border-border px-2">
        <FileCode2 size={13} strokeWidth={1.75} aria-hidden="true" className="shrink-0" />
        <nav
          aria-label="File path"
          data-tooltip={path}
          className="flex min-w-0 flex-1 items-center overflow-hidden font-mono text-base"
        >
          {parts.map((part, index) => {
            const last = index === parts.length - 1;
            return (
              <span key={`${index}:${part}`} className="flex min-w-0 items-center">
                <span
                  className={cn(
                    "truncate",
                    last ? "font-medium text-foreground" : "text-muted-foreground",
                  )}
                >
                  {part}
                </span>
                {!last && <span className="px-0.5 text-muted-foreground">/</span>}
              </span>
            );
          })}
        </nav>
        {file?.language && (
          <span className="shrink-0 font-mono text-sm text-muted-foreground">
            {file.language}
          </span>
        )}
        <button
          type="button"
          onClick={() => openProjectFile(path, firstMarked)}
          aria-label={`Open ${path} in the editor`}
          data-tooltip="Open in editor"
          className="code-open-button inline-flex h-7 shrink-0 items-center gap-1 rounded-[6px] px-2 text-base font-medium"
        >
          <ExternalLink size={12} strokeWidth={1.75} aria-hidden="true" />
          Open in editor
        </button>
      </header>

      {suggestions.length > 0 && (
        <div className="flex shrink-0 flex-col gap-1 border-b border-border p-1.5">
          {suggestions.map((change, index) => (
            <SuggestedChangeBlock key={`${index}:${change.code.slice(0, 24)}`} change={change} />
          ))}
        </div>
      )}

      {loading ? (
        <p className="m-0 px-2 py-2 text-base text-muted-foreground">
          Reading the file…
        </p>
      ) : error ? (
        <p
          role="alert"
          className="m-0 flex items-start gap-1 px-2 py-2 text-base text-muted-foreground"
        >
          <span className="shrink-0 text-destructive">
            <TriangleAlert size={12} strokeWidth={1.75} aria-hidden="true" />
          </span>
          <span className="min-w-0">{error}</span>
        </p>
      ) : (
        <div
          ref={scrollRef}
          data-scroll
          tabIndex={0}
          aria-label={`${path} contents`}
          className="code-viewer-scroll relative min-h-0 flex-1 overflow-auto font-mono text-base leading-[1.5]"
        >
          {(notesByLine.get(0) ?? []).length > 0 && (
            <div className="flex flex-col px-2 py-1.5">
              {(notesByLine.get(0) ?? []).map((note) => (
                <NoteCallout key={note.id} note={note} />
              ))}
            </div>
          )}
          {rows.map((html, index) => {
            const number = index + 1;
            const focused = marked.has(number);
            const lineNotes = notesByLine.get(number) ?? [];
            return (
              <div key={number} data-line={number}>
                <div
                  data-focus-line={focused ? "" : undefined}
                  className={cn(
                    "code-line flex min-w-0 pr-2",
                    focused && "code-line-focus",
                  )}
                >
                  <span
                    aria-hidden="true"
                    className="code-gutter shrink-0 pr-2 text-right text-sm text-muted-foreground select-none"
                  >
                    {number}
                  </span>
                  <code
                    className="min-w-0 whitespace-pre"
                    // The highlighter's own escaped markup (or escaped plain text).
                    dangerouslySetInnerHTML={{ __html: html || " " }}
                  />
                </div>
                {lineNotes.length > 0 && (
                  <div className="mb-1 ml-10 mr-2 flex flex-col gap-1 font-sans">
                    {lineNotes.map((note) => (
                      <NoteCallout key={note.id} note={note} />
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
