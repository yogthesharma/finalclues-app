// Window binding / gap / move helpers. The state (bindWindows, windowGap,
// boundWindowsPosition) stays on the manager; these functions mutate it and
// re-assert the fixed panel layout.

function createWindowBinding({ logger }) {
  // The arrow-key shortcuts stay wired, but the panels are fixed to the work
  // area, so a move request simply re-asserts their layout instead of drifting.
  function moveBoundWindows(manager, deltaX, deltaY) {
    if (!manager.bindWindows) return;
    manager.applyPanelLayout();
    logger.debug('Panel layout re-asserted after move request', { deltaX, deltaY });
  }

  function setWindowBinding(manager, enabled) {
    manager.bindWindows = enabled;

    if (enabled) {
      // Position bound windows when binding is enabled
      const mainWindow = manager.windows.get('main');
      const llmWindow = manager.windows.get('llmResponse');

      if (mainWindow && llmWindow) {
        manager.positionBoundWindows();
      }

      logger.info('Window binding enabled');
    } else {
      logger.info('Window binding disabled');
    }

    return manager.bindWindows;
  }

  function toggleWindowBinding(manager) {
    return setWindowBinding(manager, !manager.bindWindows);
  }

  function getWindowBindingStatus(manager) {
    return {
      enabled: manager.bindWindows,
      gap: manager.windowGap,
      position: manager.boundWindowsPosition
    };
  }

  function setWindowGap(manager, gap) {
    manager.windowGap = Math.max(0, gap);

    // Re-position if currently bound
    if (manager.bindWindows) {
      manager.positionBoundWindows();
    }

    logger.debug('Window gap updated', { gap: manager.windowGap });
    return manager.windowGap;
  }

  return {
    moveBoundWindows,
    setWindowBinding,
    toggleWindowBinding,
    getWindowBindingStatus,
    setWindowGap,
  };
}

module.exports = { createWindowBinding };
