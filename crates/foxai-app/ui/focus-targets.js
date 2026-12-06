// Pure helper for the in-place diagram focus highlight (classic renderer
// script, loaded before llm-response.js). The backend sends a mermaid node id
// in `window.focus`; this decides whether a rendered flowchart `g.node` is that
// node, without touching the DOM itself.
/* exported mermaidNodeMatches */

function mermaidNodeMatches(node, dataId, elementId) {
  const wanted = String(node || '');
  if (!wanted) return false;

  // Mermaid 11 puts the source node id on data-id; prefer it over the
  // generated element id.
  if (dataId !== null && dataId !== undefined && String(dataId) === wanted) return true;

  // Fallback: generated ids look like "flowchart-<node>-<index>", optionally
  // prefixed (e.g. "llm-mermaid-...-flowchart-A-0"). The capture group is the
  // source node id.
  const match = /(?:^|-)flowchart-(.+)-\d+$/.exec(String(elementId || ''));
  return !!match && match[1] === wanted;
}

if (typeof module !== 'undefined' && module.exports) {
  module.exports = { mermaidNodeMatches };
}
