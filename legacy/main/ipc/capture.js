/**
 * Capture IPC: screenshots, display enumeration, area capture, the clipboard
 * helper and the diagram overlay source.
 */

const fs = require("fs");
const path = require("path");
const { app, clipboard, ipcMain } = require("electron");

const logger = require("../../core/logger").createServiceLogger("IPC-CAPTURE");
const captureService = require("../../services/capture.service");

/** Register this module's IPC handlers on the given controller. */
function register(ctx) {
  ipcMain.handle("take-screenshot", () => ctx.triggerScreenshot());

  ipcMain.handle("list-displays", () => captureService.listDisplays());

  ipcMain.handle("capture-area", (event, options) => captureService.captureAndProcess(options));

  // Read the diagram source fresh on every request so edits made in an
  // external editor show up the next time the overlay is toggled.
  ipcMain.handle("get-diagram", () => {
    const configured = (process.env.DIAGRAM_FILE || "").trim();
    const diagramPath = configured
      ? path.resolve(configured)
      : path.join(app.getPath("userData"), "diagram.md");

    if (!fs.existsSync(diagramPath)) {
      const missing = [
        "# Diagram not found",
        "",
        "Create this file and add a Mermaid fenced code block:",
        "",
        "`" + diagramPath + "`",
        "",
        "Set `DIAGRAM_FILE` in `.env` to use a different path.",
      ].join("\n");
      return {
        ok: false,
        path: diagramPath,
        content: missing,
        error: "Diagram file not found",
      };
    }

    try {
      const content = fs.readFileSync(diagramPath, "utf8");
      return { ok: true, path: diagramPath, content, error: null };
    } catch (error) {
      logger.warn("Failed to read diagram file", {
        path: diagramPath,
        error: error.message,
      });
      return {
        ok: false,
        path: diagramPath,
        content: [
          "# Could not read diagram",
          "",
          "`" + diagramPath + "`",
          "",
          error.message,
        ].join("\n"),
        error: error.message,
      };
    }
  });

  // Provide reliable clipboard write via main process
  ipcMain.handle("copy-to-clipboard", (event, text) => {
    try {
      clipboard.writeText(String(text ?? ""));
      return true;
    } catch (e) {
      logger.error("Failed to write to clipboard", { error: e.message });
      return false;
    }
  });
}

module.exports = { register };
