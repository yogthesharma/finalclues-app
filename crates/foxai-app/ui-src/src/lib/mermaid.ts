/**
 * Mermaid diagrams, loaded lazily from the vendored `vendor/mermaid.min.js`.
 *
 * Mermaid is ~2.5 MB, so it is a static public asset (copied verbatim into the
 * build) that is only fetched the first time a ```` ```mermaid ```` block
 * appears. The main bundle stays small; the diagram feature is unchanged.
 */

interface MermaidResult {
  svg?: string;
  bindFunctions?: (element: Element) => void;
}

interface MermaidApi {
  initialize: (config: Record<string, unknown>) => void;
  render: (id: string, code: string) => MermaidResult | Promise<MermaidResult>;
}

declare global {
  interface Window {
    mermaid?: MermaidApi;
  }
}

let loader: Promise<MermaidApi | null> | null = null;
let initialized = false;

function loadScript(): Promise<MermaidApi | null> {
  if (window.mermaid) return Promise.resolve(window.mermaid);
  return new Promise((resolve) => {
    const script = document.createElement("script");
    script.src = "./vendor/mermaid.min.js";
    script.async = true;
    script.onload = () => resolve(window.mermaid ?? null);
    script.onerror = () => {
      console.warn("[overlay] could not load mermaid");
      resolve(null);
    };
    document.head.appendChild(script);
  });
}

/** Load and initialise mermaid once; resolves to `null` when unavailable. */
export function ensureMermaid(): Promise<MermaidApi | null> {
  loader ??= loadScript();
  return loader.then((mermaid) => {
    if (mermaid && !initialized) {
      try {
        mermaid.initialize({
          startOnLoad: false,
          theme: "dark",
          securityLevel: "loose",
          themeVariables: { fontSize: "16px" },
          flowchart: {
            htmlLabels: true,
            useMaxWidth: true,
            nodeSpacing: 26,
            rankSpacing: 32,
            padding: 8,
          },
          maxTextSize: 200000,
        });
        initialized = true;
      } catch (error) {
        console.warn("[overlay] mermaid.initialize failed", error);
      }
    }
    return mermaid;
  });
}

/**
 * Render `code` into `block`, keeping the `<pre><code>` fallback until the SVG
 * is ready. `onRendered` runs after the SVG is in place (used to re-apply a
 * pending node focus).
 */
export function renderMermaidBlock(
  block: HTMLElement,
  code: string,
  index: number,
  onRendered?: () => void,
): void {
  void ensureMermaid().then((mermaid) => {
    if (!mermaid) return;
    const id = `fc-mermaid-${Date.now()}-${index}-${Math.floor(Math.random() * 100000)}`;
    let rendered: MermaidResult | Promise<MermaidResult>;
    try {
      rendered = mermaid.render(id, code);
    } catch (error) {
      console.warn(
        "[overlay] mermaid render failed, keeping the code block",
        (error as Error)?.message,
      );
      return;
    }
    Promise.resolve(rendered)
      .then((result) => {
        if (!block.isConnected) return;
        const svgText = result?.svg ?? String(result ?? "");
        if (!svgText) return;
        block.innerHTML = svgText;
        const svg = block.querySelector("svg");
        if (svg) {
          svg.removeAttribute("height");
          svg.setAttribute("preserveAspectRatio", "xMidYMid meet");
        }
        if (result && typeof result.bindFunctions === "function") {
          try {
            result.bindFunctions(block);
          } catch {
            /* ignore */
          }
        }
        onRendered?.();
      })
      .catch((error) => {
        console.warn(
          "[overlay] mermaid render failed, keeping the code block",
          (error as Error)?.message ?? String(error),
        );
      })
      .finally(() => {
        try {
          document
            .querySelectorAll(`[id="${id}"], [id="d${id}"]`)
            .forEach((stray) => {
              if (!block.contains(stray)) stray.remove();
            });
        } catch {
          /* ignore */
        }
      });
  });
}
