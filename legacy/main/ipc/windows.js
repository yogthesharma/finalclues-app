/**
 * Window IPC: interaction mode, panel switching, geometry and the
 * window-binding helpers. (The hide-all / stealth paths stay in main.js.)
 */

const { ipcMain } = require("electron");

const logger = require("../../core/logger").createServiceLogger("IPC-WINDOWS");
const windowManager = require("../../managers/window.manager");

/** Register this module's IPC handlers on the given controller. */
function register(_ctx) {
  ipcMain.handle("enable-window-interaction", () => {
    windowManager.setInteractive(true);
    return windowManager.getWindowStats();
  });

  ipcMain.handle("disable-window-interaction", () => {
    windowManager.setInteractive(false);
    return windowManager.getWindowStats();
  });

  ipcMain.handle("switch-to-chat", () => {
    windowManager.switchToWindow("chat");
    return windowManager.getWindowStats();
  });

  ipcMain.handle("switch-to-skills", () => {
    windowManager.switchToWindow("skills");
    return windowManager.getWindowStats();
  });

  ipcMain.handle("resize-window", (event, { width, height }) => {
    const mainWindow = windowManager.getWindow("main");
    if (mainWindow) {
      // Enforce horizontal constraints: min ~one icon, max original width
      const minW = 60;
      const maxW = windowManager.windowConfigs?.main?.width || 520;
      const clampedWidth = Math.max(minW, Math.min(maxW, Math.round(width || minW)));
      try {
        // Match content size to the DOM so no extra transparent area remains
        mainWindow.setContentSize(Math.max(1, clampedWidth), Math.max(1, Math.round(height)));
      } catch {
        // Fallback in case setContentSize isn’t available on some platform
        mainWindow.setSize(Math.max(1, clampedWidth), Math.max(1, Math.round(height)));
      }
      logger.debug("Main window resized (content)", { width: clampedWidth, height });
    }
    return { success: true };
  });

  ipcMain.handle("move-window", (event, { deltaX, deltaY }) => {
    const mainWindow = windowManager.getWindow("main");
    if (mainWindow) {
      const [currentX, currentY] = mainWindow.getPosition();
      const newX = currentX + deltaX;
      const newY = currentY + deltaY;
      mainWindow.setPosition(newX, newY);
      logger.debug("Main window moved", {
        deltaX,
        deltaY,
        from: { x: currentX, y: currentY },
        to: { x: newX, y: newY },
      });
    }
    return { success: true };
  });

  ipcMain.handle("force-always-on-top", () => {
    windowManager.forceAlwaysOnTopForAllWindows();
    return { success: true };
  });

  // Window binding IPC handlers
  ipcMain.handle("set-window-binding", (event, enabled) => {
    return windowManager.setWindowBinding(enabled);
  });

  ipcMain.handle("toggle-window-binding", () => {
    return windowManager.toggleWindowBinding();
  });

  ipcMain.handle("get-window-binding-status", () => {
    return windowManager.getWindowBindingStatus();
  });

  ipcMain.handle("get-window-stats", () => {
    return windowManager.getWindowStats();
  });

  ipcMain.handle("set-window-gap", (event, gap) => {
    return windowManager.setWindowGap(gap);
  });

  ipcMain.handle("move-bound-windows", (event, { deltaX, deltaY }) => {
    windowManager.moveBoundWindows(deltaX, deltaY);
    return windowManager.getWindowBindingStatus();
  });

  ipcMain.handle("close-window", (event) => {
    const webContents = event.sender;
    windowManager.windows.forEach((win) => {
      if (win.webContents === webContents) {
        win.hide();
        return true;
      }
    });
    return { success: true };
  });

  // LLM window specific handlers
  ipcMain.handle("expand-llm-window", (event, contentMetrics) => {
    windowManager.expandLLMWindow(contentMetrics);
    return { success: true, contentMetrics };
  });

  ipcMain.handle("resize-llm-window-for-content", (event, contentMetrics) => {
    // Use the same expansion logic for now, can be enhanced later
    windowManager.expandLLMWindow(contentMetrics);
    return { success: true, contentMetrics };
  });
}

module.exports = { register };
