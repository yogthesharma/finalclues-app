import { memo, useMemo } from "react";

import { cn } from "../lib/cn";
import { Markdown, type MarkdownProps } from "../lib/markdown";
import { settledPrefix, splitBlocks, stripUnsureMarker } from "../lib/settled";

export interface StreamingMarkdownProps extends MarkdownProps {
  /** True while chunks are still arriving, so only settled text is rendered. */
  live: boolean;
}

interface BlockProps {
  text: string;
  withMermaid?: boolean;
  onMermaidRendered?: () => void;
}

/**
 * One settled block. Memoized by its exact text so a block that has not changed
 * is never re-rendered: its HTML, highlighting, math and mermaid work runs once.
 */
const Block = memo(function Block({
  text,
  withMermaid,
  onMermaidRendered,
}: BlockProps): React.ReactElement {
  return (
    <Markdown
      text={text}
      className="stream-block"
      withMermaid={withMermaid}
      onMermaidRendered={onMermaidRendered}
    />
  );
});

/**
 * Renders a streaming Markdown answer without letting text already on screen
 * move. While `live`, only the settled prefix is rendered — text up to a
 * completed block or sentence, never a half-written marker or an open code
 * fence — and the unsettled tail is hidden behind fixed-height typing dots.
 * Every finished block is memoized, so later chunks only append below it.
 */
export function StreamingMarkdown({
  text,
  live,
  withMermaid = false,
  className,
  containerRef,
  scrollable = false,
  id,
  tabIndex,
  ariaLabel,
  onScroll,
  onMermaidRendered,
}: StreamingMarkdownProps): React.ReactElement {
  const source = useMemo(() => stripUnsureMarker(String(text ?? "")).text, [text]);
  const blocks = useMemo(
    () => splitBlocks(live ? settledPrefix(source) : source),
    [source, live],
  );

  return (
    <div
      id={id}
      ref={containerRef}
      className={cn(className, "stream-root")}
      data-scroll={scrollable ? true : undefined}
      tabIndex={tabIndex}
      aria-label={ariaLabel}
      onScroll={onScroll}
    >
      {blocks.map((block, index) => (
        <Block
          key={`${index}:${block}`}
          text={block}
          // Only a block with a diagram depends on the flag; passing it to the
          // rest would re-render every finished block when streaming ends.
          withMermaid={withMermaid && block.includes("```mermaid")}
          onMermaidRendered={onMermaidRendered}
        />
      ))}
      {live && (
        <span className="stream-dots" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
      )}
    </div>
  );
}
