import { ChevronRight, FileCode2, Folder, FolderOpen } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import {
  autoExpandFolders,
  flatTreeRows,
  type TreeRow,
  type TreeStatuses,
} from "../../lib/codeTab";
import { cn } from "../../lib/cn";
import { projectBasename, type ProjectHighlight, type ProjectTreeNode } from "../../lib/project";

function indent(depth: number): React.CSSProperties {
  return { paddingLeft: `${4 + depth * 10}px` };
}

function TreeRowView({
  row,
  statuses,
  selected,
  focused,
  collapsed,
  onToggle,
  onSelect,
  onFocus,
  rowRef,
  onKeyDown,
}: {
  row: TreeRow;
  statuses: TreeStatuses;
  selected: boolean;
  focused: boolean;
  collapsed: boolean;
  onToggle: (path: string) => void;
  onSelect: (path: string) => void;
  onFocus: () => void;
  rowRef: (el: HTMLButtonElement | null) => void;
  onKeyDown: (event: React.KeyboardEvent<HTMLButtonElement>) => void;
}): React.ReactElement {
  const { node, depth } = row;
  const changed = statuses.changed.has(node.path);
  const highlighted = statuses.highlighted.has(node.path);
  const noteCount = statuses.noteCounts.get(node.path) ?? 0;

  if (node.dir) {
    const Icon = collapsed ? Folder : FolderOpen;
    return (
      <li role="none">
        <button
          ref={rowRef}
          type="button"
          role="treeitem"
          aria-level={depth + 1}
          aria-expanded={!collapsed}
          tabIndex={focused ? 0 : -1}
          onClick={() => onToggle(node.path)}
          onFocus={onFocus}
          onKeyDown={onKeyDown}
          style={indent(depth)}
          className="code-tree-row flex min-h-7 w-full items-center gap-1 rounded-[4px] py-0.5 pr-1 text-left text-base text-muted-foreground outline-none hover:bg-foreground/6 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <ChevronRight
            size={12}
            strokeWidth={1.75}
            aria-hidden="true"
            className={cn(
              "shrink-0 transition-transform duration-150 ease-[cubic-bezier(.2,.8,.2,1)]",
              !collapsed && "rotate-90",
            )}
          />
          <Icon size={12} strokeWidth={1.75} aria-hidden="true" className="shrink-0" />
          <span className="truncate font-medium">{node.name}</span>
        </button>
      </li>
    );
  }

  const reason = highlighted ? "Named by the coach" : "";
  return (
    <li role="none">
      <button
        ref={rowRef}
        type="button"
        role="treeitem"
        aria-level={depth + 1}
        aria-selected={selected}
        tabIndex={focused ? 0 : -1}
        onClick={() => onSelect(node.path)}
        onFocus={onFocus}
        onKeyDown={onKeyDown}
        style={indent(depth)}
        data-tooltip={
          [changed ? "changed since the meeting started" : "", reason]
            .filter(Boolean)
            .join(" · ") || node.path
        }
        className={cn(
          "code-tree-row flex min-h-7 w-full items-center gap-1 rounded-[4px] py-0.5 pr-1 text-left text-base text-muted-foreground outline-none hover:bg-foreground/6 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
          selected && "code-tree-row-selected text-foreground",
          changed && "text-foreground",
        )}
      >
        <FileCode2
          size={12}
          strokeWidth={1.75}
          aria-hidden="true"
          className="shrink-0"
        />
        <span className="min-w-0 flex-1 truncate">
          {projectBasename(node.path)}
        </span>
        {changed && (
          <span
            className="code-tree-badge shrink-0 font-mono text-sm text-muted-foreground"
            data-tooltip="Changed since the meeting started"
            aria-label="Changed since the meeting started"
          >
            M
          </span>
        )}
        {highlighted && (
          <span
            className="size-1.5 shrink-0 rounded-full bg-primary"
            data-tooltip="Named by the coach"
            aria-label="Named by the coach"
          />
        )}
        {noteCount > 0 && (
          <span
            className="code-tree-badge shrink-0 rounded-[4px] bg-foreground/8 px-1 font-mono text-sm text-foreground"
            data-tooltip={`${noteCount} open coach note${noteCount === 1 ? "" : "s"}`}
            aria-label={`${noteCount} open coach note${noteCount === 1 ? "" : "s"}`}
          >
            {noteCount}
          </span>
        )}
      </button>
    </li>
  );
}

/**
 * The Code tab's file tree (C15 §3).
 *
 * Folders open themselves once when a changed or highlighted file first needs
 * them, and the reader can collapse any of them afterwards. Rows are 28 px
 * high and the whole tree is one keyboard stop: arrow keys move, Enter opens a
 * folder or selects a file.
 */
export function CodeTree({
  tree,
  changed,
  highlights,
  statuses,
  selectedFile,
  onSelect,
}: {
  tree: ProjectTreeNode[];
  changed: string[];
  highlights: Record<string, ProjectHighlight>;
  statuses: TreeStatuses;
  selectedFile: string;
  onSelect: (path: string) => void;
}): React.ReactElement {
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [focusIndex, setFocusIndex] = useState(0);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const autoSeen = useRef<Set<string>>(new Set());

  // Open the folders a newly changed/highlighted file lives in, once.
  useEffect(() => {
    const wanted = autoExpandFolders(tree, changed, highlights);
    const fresh = [...wanted].filter((path) => !autoSeen.current.has(path));
    autoSeen.current = wanted;
    if (!fresh.length) return;
    setCollapsed((current) => {
      const next = new Set(current);
      for (const path of fresh) next.delete(path);
      return next;
    });
  }, [tree, changed, highlights]);

  const rows = useMemo(() => flatTreeRows(tree, collapsed), [tree, collapsed]);

  useEffect(() => {
    if (focusIndex <= rows.length - 1) return;
    setFocusIndex(Math.max(0, rows.length - 1));
  }, [rows.length, focusIndex]);

  const focusRow = (index: number) => {
    setFocusIndex(index);
    refs.current[index]?.focus();
  };

  const onKeyDown = (
    event: React.KeyboardEvent<HTMLButtonElement>,
    index: number,
    row: TreeRow,
  ) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      focusRow(Math.min(rows.length - 1, index + 1));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      focusRow(Math.max(0, index - 1));
    } else if (event.key === "Home") {
      event.preventDefault();
      focusRow(0);
    } else if (event.key === "End") {
      event.preventDefault();
      focusRow(rows.length - 1);
    } else if (event.key === "ArrowRight" && row.node.dir) {
      event.preventDefault();
      setCollapsed((current) => {
        if (!current.has(row.node.path)) return current;
        const next = new Set(current);
        next.delete(row.node.path);
        return next;
      });
    } else if (event.key === "ArrowLeft" && row.node.dir) {
      event.preventDefault();
      setCollapsed((current) => {
        if (current.has(row.node.path)) return current;
        const next = new Set(current);
        next.add(row.node.path);
        return next;
      });
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (row.node.dir) {
        setCollapsed((current) => {
          const next = new Set(current);
          if (next.has(row.node.path)) next.delete(row.node.path);
          else next.add(row.node.path);
          return next;
        });
      } else {
        onSelect(row.node.path);
      }
    }
  };

  return (
    <ul
      role="tree"
      aria-label="Project files"
      data-scroll
      data-no-drag
      className="m-0 flex min-h-0 flex-1 list-none flex-col gap-px overflow-y-auto p-0"
    >
      {rows.map((row, index) => (
        <TreeRowView
          key={`${row.node.dir ? "d" : "f"}:${row.node.path}`}
          row={row}
          statuses={statuses}
          selected={selectedFile === row.node.path}
          focused={focusIndex === index}
          collapsed={collapsed.has(row.node.path)}
          onToggle={(path) =>
            setCollapsed((current) => {
              const next = new Set(current);
              if (next.has(path)) next.delete(path);
              else next.add(path);
              return next;
            })
          }
          onSelect={onSelect}
          onFocus={() => setFocusIndex(index)}
          rowRef={(el) => {
            refs.current[index] = el;
          }}
          onKeyDown={(event) => onKeyDown(event, index, row)}
        />
      ))}
    </ul>
  );
}
