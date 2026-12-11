import { marked, type Tokens } from "marked";
import { useEffect, useMemo, useRef, type RefObject } from "react";

import { copyToClipboard } from "./bridge";
import { highlightCode } from "./highlight";
import { renderMathInElement } from "./math";
import { renderMermaidBlock } from "./mermaid";
import { escapeHtml } from "./pretty";

/**
 * Markdown rendering for answers, notices and help text.
 *
 * Model output is untrusted (a hostile screenshot can put markup in it): raw
 * HTML is shown as text, never rendered. Fenced ```` ```mermaid ```` blocks are
 * pulled out before parsing so both renderers work; each becomes a placeholder
 * that is replaced by a code block (the fallback) or the rendered diagram.
 * Code blocks get minimal highlighting and a Copy button, and `$…$` math is
 * rendered in place — the same pipeline as the old `renderInto`.
 */

let configured = false;

function configureMarked(): void {
  if (configured) return;
  marked.use({
    gfm: true,
    breaks: false,
    renderer: {
      html(token: Tokens.HTML | Tokens.Tag | string) {
        const raw =
          typeof token === "string"
            ? token
            : ((token as { raw?: string; text?: string }).raw ??
              (token as { text?: string }).text ??
              "");
        return escapeHtml(raw);
      },
    },
  });
  configured = true;
}

/** Render markdown to HTML with raw HTML escaped. */
export function renderMarkdown(text: unknown): string {
  const source = String(text ?? "");
  configureMarked();
  return marked.parse(source, { async: false }) as string;
}

function mermaidToken(index: number): string {
  return `FINALCLUESMERMAIDTOKEN${index}END`;
}

/** Pull fenced mermaid blocks out before markdown parsing. */
function extractMermaidBlocks(text: string): { text: string; blocks: string[] } {
  const blocks: string[] = [];
  const prepared = text.replace(
    /```mermaid([^\n]*)\r?\n([\s\S]*?)```/gi,
    (_match, info: string, body: string) => {
      const head = String(info ?? "").trim();
      const code = head ? `${head}\n${body}` : body;
      const index = blocks.push(String(code).replace(/\s+$/, "")) - 1;
      return `\n\n${mermaidToken(index)}\n\n`;
    },
  );
  return { text: prepared, blocks };
}

function renderMermaidBlocks(
  container: HTMLElement,
  blocks: string[],
  onRendered?: () => void,
): void {
  if (!blocks.length) return;
  blocks.forEach((code, index) => {
    const token = mermaidToken(index);
    const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
    let node: Node | null;
    while ((node = walker.nextNode())) {
      const value = node.nodeValue ?? "";
      const at = value.indexOf(token);
      if (at === -1) continue;

      const block = document.createElement("div");
      block.className = "mermaid-block";
      const pre = document.createElement("pre");
      const codeEl = document.createElement("code");
      codeEl.textContent = code;
      pre.appendChild(codeEl);
      block.appendChild(pre);

      const parent = node.parentNode;
      if (parent && value.trim() === token && parent.childNodes.length === 1) {
        parent.parentNode?.replaceChild(block, parent);
      } else if (parent) {
        const before = value.slice(0, at);
        const after = value.slice(at + token.length);
        if (before) parent.insertBefore(document.createTextNode(before), node);
        parent.insertBefore(block, node);
        if (after) parent.insertBefore(document.createTextNode(after), node);
        parent.removeChild(node);
      }
      renderMermaidBlock(block, code, index, onRendered);
      break;
    }
  });
}

function addCopyButtons(container: HTMLElement): void {
  container.querySelectorAll("pre").forEach((pre) => {
    if (pre.closest(".mermaid-block") || pre.querySelector(".copy-btn")) return;
    const code = pre.querySelector("code");
    const text = code ? code.textContent : pre.textContent;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy-btn";
    button.textContent = "Copy";
    button.setAttribute("aria-label", "Copy the code block");
    button.addEventListener("click", (event) => {
      event.stopPropagation();
      void copyToClipboard(text ?? "").then((ok) => {
        if (!ok) return;
        button.classList.add("copied");
        button.textContent = "Copied";
        window.setTimeout(() => {
          button.classList.remove("copied");
          button.textContent = "Copy";
        }, 1200);
      });
    });
    pre.insertBefore(button, pre.firstChild);
  });
}

function highlightCodeBlocks(container: HTMLElement): void {
  container.querySelectorAll("pre > code").forEach((codeEl) => {
    if (codeEl.closest(".mermaid-block")) return;
    const langClass = Array.from(codeEl.classList).find((name) =>
      name.startsWith("language-"),
    );
    if (!langClass) return;
    const highlighted = highlightCode(
      codeEl.textContent ?? "",
      langClass.slice("language-".length),
    );
    if (highlighted) codeEl.innerHTML = highlighted;
  });
}

export interface MarkdownProps {
  text: string;
  /** Render mermaid diagrams (off while streaming: a half fence is not one). */
  withMermaid?: boolean;
  className?: string;
  /** Forwarded to the wrapper so callers can scroll or focus it. */
  containerRef?: RefObject<HTMLDivElement | null>;
  /** Adds `data-scroll` so the shortcut scroller can find it. */
  scrollable?: boolean;
  id?: string;
  tabIndex?: number;
  ariaLabel?: string;
  onScroll?: React.UIEventHandler<HTMLDivElement>;
  /** Called after a diagram is rendered (re-applies a pending node focus). */
  onMermaidRendered?: () => void;
}

/**
 * Render markdown, then enhance it in place: diagrams, code highlighting, math
 * and Copy buttons. React owns the initial HTML; the enhancement pass runs on
 * every text change.
 */
export function Markdown({
  text,
  withMermaid = false,
  className,
  containerRef,
  scrollable = false,
  id,
  tabIndex,
  ariaLabel,
  onScroll,
  onMermaidRendered,
}: MarkdownProps): React.ReactElement {
  const localRef = useRef<HTMLDivElement>(null);
  const ref = containerRef ?? localRef;
  const { html, blocks } = useMemo(() => {
    const source = String(text ?? "");
    if (!withMermaid) {
      return { html: renderMarkdown(source), blocks: [] as string[] };
    }
    const prepared = extractMermaidBlocks(source);
    return { html: renderMarkdown(prepared.text), blocks: prepared.blocks };
  }, [text, withMermaid]);

  useEffect(() => {
    const container = ref.current;
    if (!container) return;
    renderMermaidBlocks(container, blocks, onMermaidRendered);
    highlightCodeBlocks(container);
    renderMathInElement(container);
    addCopyButtons(container);
  }, [html, blocks, ref, onMermaidRendered]);

  return (
    <div
      id={id}
      ref={ref}
      className={className}
      data-scroll={scrollable ? true : undefined}
      tabIndex={tabIndex}
      aria-label={ariaLabel}
      onScroll={onScroll}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}
