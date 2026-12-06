/**
 * Settings IPC: the settings snapshot, .env persistence, LLM key/connection
 * helpers, app icon and first-run onboarding state.
 */

const { ipcMain, BrowserWindow } = require("electron");

const logger = require("../../core/logger").createServiceLogger("IPC-SETTINGS");
const openrouterCheck = require("../../services/openrouter-check");
const windowManager = require("../../managers/window.manager");

/** Register this module's IPC handlers on the given controller. */
function register(ctx) {
  ipcMain.handle("set-api-key", (event, apiKey) => {
    openrouterCheck.updateApiKey(apiKey);
    return openrouterCheck.getStats();
  });

  ipcMain.handle("get-llm-status", () => {
    return openrouterCheck.getStats();
  });

  ipcMain.handle("test-llm-connection", async () => {
    return openrouterCheck.testConnection();
  });

  ipcMain.handle("run-llm-diagnostics", async () => {
    try {
      const connectivity = await openrouterCheck.checkNetworkConnectivity();
      const apiTest = await openrouterCheck.testConnection();

      return {
        success: true,
        connectivity,
        apiTest,
        timestamp: new Date().toISOString()
      };
    } catch (error) {
      return {
        success: false,
        error: error.message,
        timestamp: new Date().toISOString()
      };
    }
  });

  // Settings handlers
  ipcMain.handle("show-settings", () => {
    windowManager.showSettings();

    // Send current settings to the settings window
    const settingsWindow = windowManager.getWindow("settings");
    if (settingsWindow) {
      const currentSettings = ctx.getSettings();
      setTimeout(() => {
        settingsWindow.webContents.send("load-settings", currentSettings);
      }, 100);
    }

    return { success: true };
  });

  ipcMain.handle("get-settings", () => {
    return ctx.getSettings();
  });

  // First-run onboarding status — renderer can query to know whether
  // to show the welcome banner / prompt for API-key entry.
  ipcMain.handle("get-first-run-status", () => {
    try {
      return ctx.firstRunManager.getStatus();
    } catch (e) {
      logger.warn("Failed to get first-run status", { error: e.message });
      return { needsOnboarding: false, error: e.message };
    }
  });

  ipcMain.handle("complete-first-run", async () => {
    try {
      ctx.firstRunManager.markCompleted();
      ctx.isFirstRun = false;
      ctx.speechAvailable = ctx.isSpeechAvailable();
      // Show the main overlay window now that onboarding is done
      // and API keys are configured.
      await windowManager.showMainWindow();
      // Broadcast speech availability so the mic button appears
      BrowserWindow.getAllWindows().forEach((win) => {
        if (!win.isDestroyed()) {
          win.webContents.send("speech-availability", { available: ctx.speechAvailable });
        }
      });
      return { success: true };
    } catch (e) {
      return { success: false, error: e.message };
    }
  });

  ipcMain.handle("save-settings", (event, settings) => {
    return ctx.saveSettings(settings);
  });

  // Handle save settings (synchronous)
  ipcMain.on("save-settings", (event, settings) => {
    ctx.saveSettings(settings);
  });

  // Handle close settings
  ipcMain.on("close-settings", () => {
    const settingsWindow = windowManager.getWindow("settings");
    if (settingsWindow) {
      settingsWindow.hide();
    }
  });

  ipcMain.handle("update-app-icon", (event, iconKey) => {
    return ctx.updateAppIcon(iconKey);
  });
}

module.exports = { register };
