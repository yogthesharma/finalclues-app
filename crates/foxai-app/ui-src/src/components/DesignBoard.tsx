import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import { cn } from "../lib/cn";
import { Markdown } from "../lib/markdown";
import { layoutBoard, linkPaths, type PlacedBlock } from "../lib/boardLayout";
import { activeBoard, type Board, type BoardBlock } from "../state/board";
import { boardFocus, boardSelect, useOverlay } from "../state/overlay";

const MIN_SCALE = 0.5;
const FLASH_MS = 900;

/** The diagram of a `detail` block, rendered by the existing Mermaid pipeline. */
function DetailDiagram({ block }: { block: BoardBlock }): React.ReactElement | null {
  const source = block.diagram.trim();
  if (!source) return null;
  return (
    <div className="board-detail-diagram inner-surface mt-1 overflow-hidden rounded-md p-1">
      <Markdown text={`\`\`\`mermaid\n${source}\n\`\`\``} withMermaid className="markdown" />
    </div>
  );
}

function BoardCard({
  placed,
  focused,
  flash,
  onSelect,
}: {
  placed: PlacedBlock;
  focused: boolean;
  flash: boolean;
  onSelect: () => void;
}): React.ReactElement {
  const { block } = placed;
  return (
    <div
      role="button"
      tabIndex={0}
      data-block={block.id}
      data-kind={block.kind}
      data-detail={placed.detail ? "true" : undefined}
      aria-pressed={focused}
      aria-label={`${block.title}${focused ? " (focused)" : ""}`}
      onClick={onSelect}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onSelect();
        }
      }}
      style={{ left: placed.x, top: placed.y, width: placed.width, height: placed.height }}
      className={cn(
        "board-card absolute m-0 flex flex-col gap-1 overflow-hidden rounded-[10px] border border-border p-2 text-left shadow-sm transition-[border-color,box-shadow] duration-150",
        "hover:border-primary/50",
        focused && "board-card-focused border-primary ring-2 ring-primary/45",
        placed.detail && "board-card-detail border-dashed",
        flash && "board-card-flash",
      )}
    >
      <span className="flex min-w-0 items-center gap-1">
        <span
          className={cn(
            "board-kind inline-flex h-4 shrink-0 items-center rounded-full px-1.5 text-[9px] font-semibold tracking-wide uppercase",
            `board-kind-${block.kind}`,
          )}
        >
          {block.kind}
        </span>
        <span className="min-w-0 flex-1 truncate text-[12.5px] leading-tight font-semibold text-foreground">
          {block.title}
        </span>
      </span>
      {block.notes && (
        <Markdown text={block.notes} className="markdown board-card-notes min-h-0 flex-1 overflow-auto text-[11.5px]" />
      )}
      {placed.detail && <DetailDiagram block={block} />}
    </div>
  );
}

/**
 * The Design tab's board (C13): board tabs, group frames, block cards in an
 * auto-laid-out flow and labelled link arrows. Clicking a block sends
 * `board.focus`; clicking a tab sends `board.select`. Nothing is ever dragged.
 */
export function DesignBoard(): React.ReactElement | null {
  const boardState = useOverlay((s) => s.board);
  const board = activeBoard(boardState);
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLDivElement>(null);
  const [scale, setScale] = useState(1);
  const [flash, setFlash] = useState<Set<string>>(new Set());
  const seen = useRef(new Map<string, string>());

  const geometry = useMemo(() => (board ? layoutBoard(board) : null), [board]);
  const paths = useMemo(
    () => (board && geometry ? linkPaths(board, geometry) : []),
    [board, geometry],
  );

  // Fit the canvas to the panel width; a very wide board keeps a readable
  // minimum size and scrolls horizontally instead.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || !geometry) return;
    const fit = () => {
      const available = el.clientWidth - 8;
      if (available <= 0 || geometry.width <= 0) return;
      setScale(Math.max(MIN_SCALE, Math.min(1, available / geometry.width)));
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(el);
    return () => observer.disconnect();
  }, [geometry]);

  // New and updated blocks flash once; existing blocks never move on their own.
  useEffect(() => {
    if (!board) return;
    const fresh = new Set<string>();
    for (const block of board.blocks) {
      const signature = `${block.title}|${block.kind}|${block.notes}|${block.diagram}|${block.group}`;
      if (seen.current.get(block.id) !== signature) fresh.add(block.id);
      seen.current.set(block.id, signature);
    }
    if (!fresh.size) return;
    setFlash(fresh);
    const timer = window.setTimeout(() => setFlash(new Set()), FLASH_MS);
    return () => window.clearTimeout(timer);
  }, [board]);

  // A newly focused block is scrolled into view and highlighted.
  const scrollToFocus = useCallback((focus: string) => {
    if (!focus || !canvasRef.current) return;
    const target = canvasRef.current.querySelector<HTMLElement>(
      `[data-block="${CSS.escape(focus)}"]`,
    );
    target?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, []);

  useEffect(() => {
    if (board?.focus) scrollToFocus(board.focus);
  }, [board?.focus, board?.id, scrollToFocus]);

  if (!board || !geometry) return null;

  return (
    <div className="flex h-[42vh] max-h-[440px] min-h-[200px] flex-col gap-2">
      {boardState.boards.length > 1 && (
        <div role="tablist" aria-label="Design boards" className="flex flex-wrap items-center gap-1">
          {boardState.boards.map((entry: Board) => (
            <button
              key={entry.id}
              type="button"
              role="tab"
              aria-selected={entry.id === board.id}
              onClick={() => boardSelect(entry.id)}
              className={cn(
                "max-w-[10rem] min-h-7 truncate rounded-full border border-border px-2 py-0.5 text-[11px] text-muted-foreground",
                entry.id === board.id && "surface-primary border-primary/50 font-semibold text-foreground",
              )}
            >
              {entry.title}
            </button>
          ))}
        </div>
      )}

      <div ref={scrollRef} className="board-scroll min-h-0 flex-1 overflow-auto">
        <div
          style={{ width: geometry.width * scale, height: geometry.height * scale }}
          className="relative"
        >
          <div
            ref={canvasRef}
            className="board-canvas absolute top-0 left-0 origin-top-left"
            style={{
              width: geometry.width,
              height: geometry.height,
              transform: `scale(${scale})`,
            }}
          >
            {geometry.frames.map((frame) => (
              <div
                key={frame.id}
                aria-hidden="true"
                className="board-frame absolute rounded-[12px] border border-dashed border-muted-foreground/35"
                style={{
                  left: frame.x,
                  top: frame.y,
                  width: frame.width,
                  height: frame.height,
                }}
              >
                <span className="inner-surface-strong absolute -top-2.5 left-2 rounded-full px-1.5 text-[10px] font-semibold tracking-wide text-muted-foreground uppercase">
                  {frame.title}
                </span>
              </div>
            ))}

            <svg
              className="pointer-events-none absolute inset-0"
              width={geometry.width}
              height={geometry.height}
              aria-hidden="true"
            >
              <defs>
                <marker
                  id="board-arrow"
                  viewBox="0 0 10 10"
                  refX="9"
                  refY="5"
                  markerWidth="7"
                  markerHeight="7"
                  orient="auto-start-reverse"
                >
                  <path d="M0,0 L10,5 L0,10 z" className="board-arrowhead" />
                </marker>
              </defs>
              {paths.map((path) => (
                <g key={path.id}>
                  <line
                    x1={path.x1}
                    y1={path.y1}
                    x2={path.x2}
                    y2={path.y2}
                    className={cn("board-link", path.dotted && "board-link-dotted")}
                    markerEnd="url(#board-arrow)"
                  />
                  {path.label && (
                    <text
                      x={path.cx}
                      y={path.cy - 3}
                      textAnchor="middle"
                      className="board-link-label"
                    >
                      {path.label}
                    </text>
                  )}
                </g>
              ))}
            </svg>

            {geometry.blocks.map((placed) => (
              <BoardCard
                key={placed.block.id}
                placed={placed}
                focused={board.focus === placed.block.id}
                flash={flash.has(placed.block.id)}
                onSelect={() =>
                  boardFocus(board.focus === placed.block.id ? "" : placed.block.id)
                }
              />
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
