import { ExternalLink, FileCode2, TriangleAlert, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { cn } from "../lib/cn";
import {
  escapeCodeText,
  highlightCode,
  highlightedLines,
} from "../lib/highlight";
import {
  projectBasename,
  projectFileText,
  type ProjectFileText,
} from "../lib/project";
import { openProjectFile } from "../state/project";

/**
 * How much text the highlighter scans for the preview. The Rust side already
 * caps the text at 200 KiB; that is the same order of magnitude as the file.
 */
const PREVIEW_HIGHLIGHT_LIMIT = 200 * 1024;

/**
 * The Code tab's read-only file preview (C15 §3).
 *
 * Selecting a file in the tree shows what the scanner already shared, with
 * line numbers and the overlay's own highlighter. Nothing is read from disk
 * here: the Rust command serves the scanner's in-memory copy, so a secret or
 * ignored file cannot be shown. The lines the coach's notes or the answer name
 * are marked and scrolled into view; **Open** still asks the editor to show
 * the file at the first of them.
 */
export function ProjectFilePreview({
  path,
  lines,
  revision,
  onClose,
}: {
  path: string;
  /** Lines the agent's highlights name in this file, ascending and deduped. */
  lines: number[];
  /** Bumped on every `project-files` frame, so the preview tracks edits. */
  revision: number;
  onClose: () => void;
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

  const firstMarked = lines.find((line) => line > 0) ?? 0;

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

  return (
    <section
      aria-label={`Preview of ${path}`}
      data-no-drag
      className="project-preview flex min-w-0 flex-col gap-1 overflow-hidden rounded-[8px] border border-border"
    >
      <div className="flex min-h-7 items-center gap-1 px-1.5">
        <FileCode2
          size={12}
          strokeWidth={1.75}
          aria-hidden="true"
          className="shrink-0 text-muted-foreground"
        />
        <span className="min-w-0 flex-1 truncate text-xs font-medium text-foreground">
          {projectBasename(path)}
        </span>
        {file?.language && (
          <span className="shrink-0 font-mono text-[10px] text-muted-foreground">
            {file.language}
          </span>
        )}
        <button
          type="button"
          aria-label={`Open ${path} in the editor`}
          data-tooltip="Open in editor"
          onClick={() => openProjectFile(path, lines[0] ?? 0)}
          className="inline-flex size-7 shrink-0 items-center justify-center rounded-[6px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
        >
          <ExternalLink size={12} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <button
          type="button"
          aria-label="Close the preview"
          data-tooltip="Close"
          onClick={onClose}
          className="inline-flex size-7 shrink-0 items-center justify-center rounded-[6px] text-muted-foreground hover:bg-foreground/6 hover:text-foreground"
        >
          <X size={12} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
      <p
        className="m-0 truncate px-1.5 font-mono text-[10px] text-muted-foreground"
        data-tooltip={path}
      >
        {path}
        {file?.truncated ? " — first part shown" : ""}
      </p>

      {loading ? (
        <p className="m-0 px-1.5 py-2 text-xs text-muted-foreground">
          Reading the file…
        </p>
      ) : error ? (
        <p
          role="alert"
          className="m-0 flex items-start gap-1 px-1.5 py-2 text-xs text-muted-foreground"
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
          className="project-preview-scroll relative max-h-[220px] overflow-auto font-mono text-[11px] leading-[1.45]"
        >
          {rows.map((html, index) => {
            const number = index + 1;
            const focused = marked.has(number);
            return (
              <div
                key={number}
                data-line={number}
                data-focus-line={focused ? "" : undefined}
                className={cn(
                  "project-preview-line flex min-w-0 pr-2",
                  focused && "project-preview-line-focus",
                )}
              >
                <span
                  aria-hidden="true"
                  className="project-preview-gutter shrink-0 pr-2 text-right text-[10px] text-muted-foreground opacity-70 select-none"
                >
                  {number}
                </span>
                <code
                  className="min-w-0 whitespace-pre"
                  // The highlighter's own escaped markup (or escaped plain text).
                  dangerouslySetInnerHTML={{ __html: html || " " }}
                />
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
