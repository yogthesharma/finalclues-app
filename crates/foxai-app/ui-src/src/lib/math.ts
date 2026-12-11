/**
 * A tiny LaTeX-to-HTML renderer for `$inline$` and `$$display$$` math, ported
 * from the old `mathrender.js`. It is deliberately small: fractions, a symbol
 * table, super/subscripts and brace stripping. Good enough for the answers the
 * model produces, with no KaTeX/MathJax download.
 */

function escapeHtmlStr(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

const SYMBOLS: Record<string, string> = {
  "\\cdot": "·", "\\times": "×", "\\div": "÷", "\\pm": "±", "\\mp": "∓",
  "\\le": "≤", "\\leq": "≤", "\\ge": "≥", "\\geq": "≥", "\\neq": "≠",
  "\\ne": "≠", "\\to": "→", "\\rightarrow": "→", "\\leftarrow": "←",
  "\\Rightarrow": "⇒", "\\iff": "⇔", "\\infty": "∞", "\\in": "∈",
  "\\notin": "∉", "\\subset": "⊂", "\\subseteq": "⊆", "\\cup": "∪",
  "\\cap": "∩", "\\forall": "∀", "\\exists": "∃", "\\emptyset": "∅",
  "\\ldots": "…", "\\dots": "…", "\\cdots": "⋯", "\\equiv": "≡",
  "\\approx": "≈", "\\sim": "∼", "\\sum": "∑", "\\prod": "∏", "\\int": "∫",
  "\\sqrt": "√", "\\partial": "∂", "\\nabla": "∇", "\\alpha": "α",
  "\\beta": "β", "\\gamma": "γ", "\\delta": "δ", "\\epsilon": "ε",
  "\\varepsilon": "ε", "\\zeta": "ζ", "\\eta": "η", "\\theta": "θ",
  "\\kappa": "κ", "\\lambda": "λ", "\\mu": "μ", "\\nu": "ν", "\\xi": "ξ",
  "\\pi": "π", "\\rho": "ρ", "\\sigma": "σ", "\\tau": "τ", "\\phi": "φ",
  "\\varphi": "φ", "\\chi": "χ", "\\psi": "ψ", "\\omega": "ω",
  "\\Gamma": "Γ", "\\Delta": "Δ", "\\Theta": "Θ", "\\Lambda": "Λ",
  "\\Pi": "Π", "\\Sigma": "Σ", "\\Phi": "Φ", "\\Omega": "Ω",
  "\\bmod": "mod", "\\mod": "mod", "\\gcd": "gcd", "\\log": "log",
  "\\ln": "ln", "\\lg": "lg", "\\min": "min", "\\max": "max", "\\deg": "deg",
  "\\dim": "dim", "\\lfloor": "⌊", "\\rfloor": "⌋", "\\lceil": "⌈",
  "\\rceil": "⌉", "\\langle": "⟨", "\\rangle": "⟩", "\\,": " ", "\\;": " ",
  "\\:": " ", "\\!": "", "\\quad": "  ", "\\qquad": "    ",
};

function latexToHtml(tex: string): string {
  let s = escapeHtmlStr(tex);
  s = s.replace(/\\frac\s*\{([^{}]*)\}\s*\{([^{}]*)\}/g, "($1)/($2)");
  s = s.replace(
    /\\(?:text|mathrm|mathbf|mathit|mathcal|operatorname)\s*\{([^{}]*)\}/g,
    "$1",
  );
  s = s.replace(/\\[a-zA-Z]+|\\[,;:!]/g, (m) => SYMBOLS[m] ?? "");
  s = s
    .replace(/\\%/g, "%")
    .replace(/\\_/g, "_")
    .replace(/\\&/g, "&amp;")
    .replace(/\\#/g, "#");
  s = s.replace(/\^\{([^{}]*)\}/g, "<sup>$1</sup>");
  s = s.replace(/\^([A-Za-z0-9])/g, "<sup>$1</sup>");
  s = s.replace(/_\{([^{}]*)\}/g, "<sub>$1</sub>");
  s = s.replace(/_([A-Za-z0-9])/g, "<sub>$1</sub>");
  s = s.replace(/[{}]/g, "");
  return s;
}

function convertMathText(text: string): string | null {
  if (text.indexOf("$") === -1) return null;
  const re = /\$\$([\s\S]+?)\$\$|\$([^$\n]+?)\$/g;
  let out = "";
  let last = 0;
  let found = false;
  let match: RegExpExecArray | null;
  while ((match = re.exec(text)) !== null) {
    found = true;
    out += escapeHtmlStr(text.slice(last, match.index));
    const tex = match[1] != null ? match[1] : match[2];
    out += `<span class="math">${latexToHtml(tex)}</span>`;
    last = re.lastIndex;
  }
  if (!found) return null;
  out += escapeHtmlStr(text.slice(last));
  return out;
}

/**
 * Replace `$…$` math in the text nodes of `root` with rendered spans. Skips
 * code, pre, script and style subtrees, exactly like the old renderer.
 */
export function renderMathInElement(root: HTMLElement | null): void {
  if (!root || typeof document === "undefined") return;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      if (!node.nodeValue || node.nodeValue.indexOf("$") === -1) {
        return NodeFilter.FILTER_REJECT;
      }
      let parent = node.parentNode;
      while (parent && parent !== root) {
        const tag = parent.nodeName;
        if (tag === "CODE" || tag === "PRE" || tag === "SCRIPT" || tag === "STYLE") {
          return NodeFilter.FILTER_REJECT;
        }
        parent = parent.parentNode;
      }
      return NodeFilter.FILTER_ACCEPT;
    },
  });
  const targets: Text[] = [];
  let node: Node | null;
  while ((node = walker.nextNode())) targets.push(node as Text);
  for (const text of targets) {
    const html = convertMathText(text.nodeValue ?? "");
    if (html == null) continue;
    const span = document.createElement("span");
    span.innerHTML = html;
    text.parentNode?.replaceChild(span, text);
  }
}
