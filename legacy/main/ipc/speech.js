/**
 * Speech IPC: voice availability and the start/stop controls the overlay
 * buttons use. Voice capture itself runs in the Python backend.
 */

const { BrowserWindow, ipcMain } = require("electron");

/** Register this module's IPC handlers on the given controller. */
function register(ctx) {
  ipcMain.handle("get-speech-availability", () => {
    return ctx.isSpeechAvailable();
  });

  // Voice runs in the Python backend (system audio, other person only).
  ipcMain.handle("start-speech-recognition", async () => {
    if (!ctx.backendVoiceReady()) return { isRecording: false, error: "Voice is not available yet" };
    await ctx.setBackendVoice(true);
    return { isRecording: true };
  });

  ipcMain.handle("stop-speech-recognition", async () => {
    if (!ctx.backendVoiceReady()) return { isRecording: false };
    await ctx.setBackendVoice(false);
    return { isRecording: false };
  });

  ipcMain.on("main-window-ready", () => {
    // Re-check availability whenever the main overlay finishes loading;
    // this covers first-run where the window was hidden during onboarding.
    ctx.speechAvailable = ctx.isSpeechAvailable();
    BrowserWindow.getAllWindows().forEach((win) => {
      if (!win.isDestroyed()) {
        win.webContents.send("speech-availability", { available: ctx.speechAvailable });
      }
    });
  });
}

module.exports = { register };
