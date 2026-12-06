// Pure layout maths for the two fixed overlay panels. No Electron imports so
// the positioning rules can be unit tested with plain node:test.
//
//   LEFT  context panel = the llmResponse window (llm-response.html)
//   RIGHT say panel     = the chat window (chat.html)
//
// Both panels are placed relative to the active display's work area: the
// hidden command-bar window is never used as a positioning anchor.

const MARGIN = 24;
const GAP = 12;
const CONTEXT_WIDTH_RATIO = 0.46;
const SAY_WIDTH_RATIO = 0.34;
const SAY_HEIGHT_RATIO = 0.6;

function normalizeWorkArea(workArea = {}) {
  const source = workArea || {};
  const value = (key) => (Number.isFinite(source[key]) ? source[key] : 0);
  return {
    x: value('x'),
    y: value('y'),
    width: Math.max(0, value('width')),
    height: Math.max(0, value('height')),
  };
}

/**
 * Compute the bounds of the context and say panels for a display work area.
 * @param {{x:number, y:number, width:number, height:number}} workArea
 * @returns {{context:{x:number,y:number,width:number,height:number},
 *            say:{x:number,y:number,width:number,height:number}}}
 */
function computePanelLayout(workArea) {
  const area = normalizeWorkArea(workArea);

  const context = {
    x: area.x + MARGIN,
    y: area.y + MARGIN,
    width: Math.min(
      Math.round(area.width * CONTEXT_WIDTH_RATIO),
      Math.max(0, Math.round(area.width - 2 * MARGIN))
    ),
    height: Math.max(0, Math.round(area.height - 2 * MARGIN)),
  };

  const sayX = context.x + context.width + GAP;
  const say = {
    x: sayX,
    y: context.y,
    width: Math.max(
      0,
      Math.min(
        Math.round(area.width * SAY_WIDTH_RATIO),
        Math.max(0, Math.round(area.x + area.width - MARGIN - sayX))
      )
    ),
    height: Math.max(0, Math.round(area.height * SAY_HEIGHT_RATIO)),
  };

  return { context, say };
}

/** Round a bounds object to whole pixels. */
function roundBounds(bounds) {
  return {
    x: Math.round(bounds.x),
    y: Math.round(bounds.y),
    width: Math.round(bounds.width),
    height: Math.round(bounds.height),
  };
}

/**
 * Compute a content-fitted window size (used by the legacy expand path).
 * @param {{lineCount?:number, avgLineLength?:number}|null} contentMetrics
 * @param {{x:number, y:number, width:number, height:number}} workArea
 * @returns {{width:number, height:number}}
 */
function computeContentWindowSize(contentMetrics, workArea) {
  const area = normalizeWorkArea(workArea);

  let width = 840; // Default window width
  let height = 480; // Default window height

  if (contentMetrics && typeof contentMetrics === 'object') {
    const lineCount = Number(contentMetrics.lineCount) || 20;
    const avgLineLength = Number(contentMetrics.avgLineLength) || 80;

    width = Math.min(Math.max(avgLineLength * 8, 500), area.width * 0.8);
    height = Math.min(Math.max(lineCount * 25 + 100, 300), area.height * 0.8);
  }

  return {
    width: Math.round(Number(width)) || 840,
    height: Math.round(Number(height)) || 480,
  };
}

module.exports = {
  computePanelLayout,
  computeContentWindowSize,
  roundBounds,
  PANEL_MARGIN: MARGIN,
  PANEL_GAP: GAP,
};
