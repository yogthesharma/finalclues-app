/**
 * Application IPC: opening external links, closing the onboarding wizard and
 * quitting the app. (restart-app-for-stealth stays in main.js.)
 */

const { app, globalShortcut, ipcMain, shell } = require("electron");

const logger = require("../../core/logger").createServiceLogger("IPC-APP");
const windowManager = require("../../managers/window.manager");

/** Register this module's IPC handlers on the given controller. */
function register(_ctx) {
  // Open a URL in the system browser (used by the GitHub star button
  // in onboarding).
  ipcMain.handle("open-external", async (_event, url) => {
    try {
      if (typeof url !== "string" || !/^https?:\/\//i.test(url)) {
        return { ok: false, error: "Invalid URL" };
      }
      await shell.openExternal(url);
      return { ok: true };
    } catch (e) {
      logger.warn("Failed to open external URL", { url, error: e.message });
      return { ok: false, error: e.message };
    }
  });

  // Close the onboarding wizard window.
  ipcMain.handle("close-onboarding", () => {
    try {
      windowManager.closeOnboarding();
      return { success: true };
    } catch (e) {
      return { success: false, error: e.message };
    }
  });

  // Renderers quit with api.send('quit-app') / electronAPI.quit(), both of
  // which use the fire-and-forget send() path.
  ipcMain.on("quit-app", () => {
    logger.info("Quit app requested via IPC");
    try {
      windowManager.destroyAllWindows();
      globalShortcut.unregisterAll();
      app.quit();
      setTimeout(() => process.exit(0), 1000);
    } catch (error) {
      logger.error("Error during quit:", error);
      process.exit(1);
    }
  });
}

module.exports = { register };
