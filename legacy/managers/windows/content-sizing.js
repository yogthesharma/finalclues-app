// Content-fitted sizing for the overlay panels. The maths lives in
// panel-layout.js; this module only bridges it to the manager state.

const { computeContentWindowSize } = require('../panel-layout');

function createContentSizing({ logger }) {
  /**
   * Re-assert the fixed panel layout. The panels have a fixed size now, so
   * the content metrics only show up in the debug log.
   */
  function expandContentWindow(manager, contentMetrics = null) {
    const llmWindow = manager.windows.get('llmResponse');
    if (!llmWindow || manager.isScreenBeingShared) return;

    // The panel has a fixed size; content is fitted by the renderer instead.
    manager.applyPanelLayout();
    const [width, height] = llmWindow.getSize();

    logger.debug('LLM window layout re-applied', {
      size: `${width}x${height}`,
      basedOnContent: !!contentMetrics,
      fixedLayout: true
    });
  }

  /** Content-fitted window size for a display work area. */
  function computeOptimalSize(workArea, contentMetrics) {
    return computeContentWindowSize(contentMetrics, workArea);
  }

  return { expandContentWindow, computeOptimalSize };
}

module.exports = { createContentSizing };
