import { ChevronLeft, ChevronRight, TriangleAlert } from "lucide-react";
import { useEffect, useMemo, useRef } from "react";

import { cn } from "../lib/cn";
import { escapeCodeText, highlightCode, highlightedLines } from "../lib/highlight";
import { prettyKeys } from "../lib/pretty";
import { noteLocation } from "../state/coach";
import { activeItem, type Item, type ItemVersion } from "../state/items";
import { selectItem, selectVersion, useOverlay } from "../state/overlay";
import { StreamingMarkdown } from "./StreamingMarkdown";
import { IconButton } from "./ui/IconButton";

const HIGHLIGHT_LIMIT = 200 * 1024;

const LANG_FOR_KIND: Record<string, string> = {
  tree: "text",
  commands: "bash",
};

function versionLabel(version: ItemVersion): string {
  if (!version.label) return "";
  return version.line > 0 ? `${version.label} · line ${version.line}` : version.label;
}

function CodeLines({
  item,
  version,
}: {
  item: Item;
  version: ItemVersion;
}): React.ReactElement {
  const rows = useMemo(() => {
    const lang = version.lang || LANG_FOR_KIND[item.kind] || "";
    const highlighted =
      item.kind === "code" || item.kind === "commands"
        ? highlightCode(version.content, lang, HIGHLIGHT_LIMIT)
        : null;
    if (highlighted) return highlightedLines(highlighted);
    return version.content.split("\n").map((line) => escapeCodeText(line));
  }, [item.kind, version.content, version.lang]);
  const changed = useMemo(() => new Set(version.changedLines), [version.changedLines]);
  // A fix points at a line in the file, not in the snippet: no line is marked
  // for it, the caption names it instead.
  return (
    <div className="py-1.5 font-mono text-base leading-[1.5]">
      {rows.map((html, index) => {
        const number = index + 1;
        return (
          <div
            key={number}
            data-line={number}
            data-changed={changed.has(number) ? "" : undefined}
            className={cn(
              "code-line flex min-w-0 pr-2",
              changed.has(number) && "code-line-focus",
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
        );
      })}
    </div>
  );
}

/** The newest open bug or error that came without code, as one line. */
function NoteLine(): React.ReactElement | null {
  const note = useOverlay(
    (s) => s.coachNotes.find((entry) => !entry.resolved && !entry.code) ?? null,
  );
  if (!note) return null;
  const location = noteLocation(note);
  return (
    <p
      role="status"
      className="m-0 flex min-w-0 shrink-0 items-center gap-1.5 rounded-[10px] border border-border px-2.5 py-1.5 text-sm"
    >
      <TriangleAlert
        size={13}
        strokeWidth={1.75}
        aria-hidden="true"
        className={note.severity === "bug" ? "shrink-0 text-destructive" : "shrink-0 text-warning"}
      />
      <span className="min-w-0 truncate font-semibold text-foreground">{note.title}</span>
      {location && (
        <span className="ml-auto shrink-0 truncate text-xs text-muted-foreground">{location}</span>
      )}
    </p>
  );
}

/**
 * The Code tab's items: one file, snippet, diagram or folder tree at a time,
 * with every version it had in this meeting. The item chips switch the item;
 * the arrows switch the version (Ctrl+Alt+J/K and Ctrl+Alt+[/] do the same).
 */
export function ItemsPanel(): React.ReactElement | null {
  const items = useOverlay((s) => s.items);
  const item = activeItem(items);
  const bodyRef = useRef<HTMLDivElement>(null);
  const versionIndex = item?.current ?? 0;
  const version = item ? item.versions[versionIndex] : undefined;
  const itemKey = item?.key ?? "";
  const versionAt = version?.at ?? 0;

  // A new item or version starts at its top.
  useEffect(() => {
    if (bodyRef.current) bodyRef.current.scrollTop = 0;
  }, [itemKey, versionIndex, versionAt]);

  if (!item || !version) return null;
  const total = item.versions.length;
  const caption = versionLabel(version);
  const prevHint = ` (${prettyKeys("Ctrl+Alt+BracketLeft")})`;
  const nextHint = ` (${prettyKeys("Ctrl+Alt+BracketRight")})`;

  return (
    <section aria-label="Code items" className="flex min-h-0 flex-1 flex-col gap-1.5">
      <NoteLine />
      <div className="flex min-h-7 shrink-0 items-center gap-1">
        {items.items.length > 1 ? (
          <div
            role="tablist"
            aria-label="Files and snippets"
            className="flex min-w-0 flex-1 gap-1 overflow-x-auto [scrollbar-width:none]"
          >
            {items.items.map((entry) => {
              const active = entry.key === item.key;
              return (
                <button
                  key={entry.key}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => selectItem(entry.key)}
                  className={cn(
                    "inline-flex h-7 max-w-[180px] shrink-0 items-center gap-1 rounded-full border px-2.5 text-xs transition-colors duration-150",
                    active
                      ? "border-primary/40 bg-primary/12 font-medium text-foreground"
                      : "border-border text-muted-foreground hover:bg-foreground/6 hover:text-foreground",
                  )}
                >
                  <span className="truncate">{entry.title}</span>
                  {entry.versions.length > 1 && (
                    <span className="shrink-0 text-[10px] text-muted-foreground">
                      v{entry.versions.length}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        ) : (
          <p className="m-0 min-w-0 flex-1 truncate text-sm font-medium text-foreground">
            {item.title}
          </p>
        )}
        {total > 1 && (
          <div
            aria-label="Versions"
            className="ml-auto flex shrink-0 items-center gap-0.5"
          >
            <IconButton
              size="sm"
              label={`Older version${prevHint}`}
              disabled={item.current === 0}
              onClick={() => selectVersion(item.key, item.current - 1)}
            >
              <ChevronLeft size={14} strokeWidth={1.75} aria-hidden="true" />
            </IconButton>
            <span
              aria-live="polite"
              className="min-w-[44px] text-center text-xs tabular-nums text-muted-foreground"
            >
              v{item.current + 1} / {total}
            </span>
            <IconButton
              size="sm"
              label={`Newer version${nextHint}`}
              disabled={item.current === total - 1}
              onClick={() => selectVersion(item.key, item.current + 1)}
            >
              <ChevronRight size={14} strokeWidth={1.75} aria-hidden="true" />
            </IconButton>
          </div>
        )}
      </div>
      {caption && (
        <p className="m-0 shrink-0 truncate text-xs text-muted-foreground">{caption}</p>
      )}
      <div
        id="items-body"
        ref={bodyRef}
        data-scroll
        tabIndex={0}
        aria-label={`${item.title}, version ${item.current + 1} of ${total}`}
        className={cn(
          "min-h-0 flex-1 overflow-auto rounded-[10px]",
          item.kind === "diagram" ? "p-2" : "code-viewer",
        )}
      >
        {item.kind === "diagram" ? (
          <StreamingMarkdown
            text={"```mermaid\n" + version.content + "\n```"}
            live={false}
            withMermaid
          />
        ) : (
          <CodeLines item={item} version={version} />
        )}
      </div>
    </section>
  );
}
