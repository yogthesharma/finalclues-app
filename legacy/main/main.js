const path = require("path");
const fs = require("fs");
const { fileURLToPath } = require("url");
const { app, clipboard, globalShortcut, session, ipcMain } = require("electron");

// ── Settings / .env ──
// The settings store owns the .env location and loads dotenv, so requiring it
// first guarantees that every module reading process.env at require time sees
// the configured values.
const settingsStore = require("./src/main/settings-store");
const { ENV_PATH } = settingsStore;

// ── Linux GPU process crash workaround ──
// On many Linux setups (Wayland, X11 without GPU drivers, Docker, headless,
// or systems with broken Mesa/NVIDIA stacks), Chromium's GPU process crashes
// on startup with:
//   FATAL:gpu_data_manager_impl_private.cc(448)] GPU process isn't usable.
// This kills the entire app and can leave orphan helper processes that
// exhaust the X11 client limit, producing "Maximum number of clients reached".
//
// Disabling hardware acceleration and the GPU subprocess forces Chromium to
// render via the CPU (SwiftShader). Fox AI's UI is light enough that
// this is imperceptible, and it eliminates the GPU crash entirely.
if (process.platform === "linux") {
  app.disableHardwareAcceleration();
  app.commandLine.appendSwitch("disable-gpu");
  app.commandLine.appendSwitch("disable-gpu-compositing");
  app.commandLine.appendSwitch("disable-software-rasterizer");
  app.commandLine.appendSwitch("disable-gpu-sandbox");
  // On X11 only; harmless on Wayland. Prevents Chromium from spawning a
  // compositor process that adds another X11 client.
  app.commandLine.appendSwitch("in-process-gpu");
}

// Keep Chromium network noise out of the terminal; app-level logs still go through Winston.
app.commandLine.appendSwitch("log-level", "3");
app.commandLine.appendSwitch("disable-background-networking");
app.commandLine.appendSwitch("disable-component-update");
app.commandLine.appendSwitch("disable-domain-reliability");
app.commandLine.appendSwitch("no-pings");

const logger = require("./src/core/logger").createServiceLogger("MAIN");
const config = require("./src/core/config");
const FirstRunManager = require("./src/core/first-run");

const { AUTO_SCREENSHOT_STATUS, autoScreenshotRequest } = require("./src/core/auto-screenshot");
const { nextDictationAction } = require("./src/core/dictation");

// ── Global crash guard ──
// Log unexpected exceptions and keep the overlay alive instead of quitting
// in the middle of a call.
process.on("uncaughtException", (err) => {
  logger.error("Uncaught exception (kept alive)", {
    error: err && err.message,
    stack: err && err.stack,
  });
});
process.on("unhandledRejection", (reason) => {
  logger.error("Unhandled rejection (kept alive)", {
    reason: String((reason && reason.message) || reason),
  });
});

// Services
// Screen capture (image-based)
const captureService = require("./src/services/capture.service");

// A copied traceback is only used as error-capture text when it really looks
// like one; otherwise Cmd+Shift+E takes a screenshot of the terminal instead.
// Strict on purpose: copied code that merely contains the word "error" (an
// HTTPException, an `error` variable) must not be mistaken for a traceback.
const ERROR_TEXT_PATTERN = /Traceback \(most recent call last\)|^\s*(?:Uncaught\s+)?[\w.]*(?:Error|Exception)\b(?:\s*\[[^\]]*\])?:|^\s*error(?:\[\w+\])?:|\bpanic:|\bFAILED\b|\bUncaught\b|^\s+at\s+\S.*:\d+(?::\d+)?\)?\s*$|\bFile\s+"[^"]+",\s+line\s+\d+|\bexit(?:ed with)? code\s+[1-9]/m;
const MAX_ERROR_TEXT_CHARS = 20000;

// Managers
const windowManager = require("./src/managers/window.manager");
const sessionManager = require("./src/managers/session.manager");

// ── Main-process modules ──
const captureIpc = require("./src/main/ipc/capture");
const windowsIpc = require("./src/main/ipc/windows");
const sessionIpc = require("./src/main/ipc/session");
const settingsIpc = require("./src/main/ipc/settings");
const appIpc = require("./src/main/ipc/app");
const speechIpc = require("./src/main/ipc/speech");
const shortcuts = require("./src/main/shortcuts");
const backendBridge = require("./src/main/backend-bridge");
const appIcon = require("./src/main/app-icon");

class ApplicationController {
  constructor() {
    this.isReady = false;
    this.starting = false;
    this.activeSkill = "dsa";
    // turn_id -> view from the last primary window.start. Project views are
    // rendered by the backend on window.done, so their deltas are not streamed.
    this.windowTurnViews = new Map();
    // True while Cmd+Shift+\ is flushing, so a held key cannot double-fire.
    this._flushing = false;
  // Default to C++ so language is enforced from first run
  this.codingLanguage = process.env.CODING_LANGUAGE || "python";
    this.speechAvailable = false;
    // Alt+M push-to-talk: local toggle state is re-synced from dictation.status.
    this._dictationState = "idle";
    this._dictationTurnId = null;
    this._dictationPendingText = null;
    this._dictationSeq = 0;

    // First-run onboarding: detects missing .env / API key and triggers
    // a settings-window prompt on first launch so users don't have to
    // dig through docs to figure out they need an OpenRouter API key.
    this.firstRunManager = new FirstRunManager({
      logger: logger,
      // .env and the sentinel both live in userData so they survive cwd
      // changes and read-only install dirs (the app may be launched from
      // any directory). ENV_PATH is the same file dotenv loaded at startup
      // and that persistEnvUpdates() writes to.
      envPath: ENV_PATH,
      sentinelPath: path.join(app.getPath("userData"), ".foxai-firstrun-completed"),
    });
    this.isFirstRun = false;

    // Window configurations for reference
    this.windowConfigs = {
      main: { title: "Fox AI" },
      chat: { title: "Chat" },
      llmResponse: { title: "AI Response" },
      settings: { title: "Settings" },
    };

    this.setupStealth();
    this.setupEventHandlers();
  }

  setupStealth() {
    if (config.get("stealth.disguiseProcess")) {
      process.title = config.get("app.processTitle");
    }

    // Set default stealth app name early
    if (app && typeof app.setName === 'function') {
      app.setName("Terminal ");
    }
    process.title = "Terminal ";

    if (
      process.platform === "darwin" &&
      config.get("stealth.noAttachConsole")
    ) {
      process.env.ELECTRON_NO_ATTACH_CONSOLE = "1";
      process.env.ELECTRON_NO_ASAR = "1";
    }
  }

  setupEventHandlers() {
    app.whenReady().then(() => this.onAppReady());
    app.on("window-all-closed", () => this.onWindowAllClosed());
    app.on("activate", () => this.onActivate());
    app.on("will-quit", () => this.onWillQuit());

    this.setupIPCHandlers();
  }

  handleSecondInstance() {
    logger.info("Second instance launch detected; focusing existing windows");

    const focusExistingWindows = () => {
      try {
        const mainWindow = windowManager.getWindow("main");
        if (mainWindow) {
          if (mainWindow.isMinimized && mainWindow.isMinimized()) {
            mainWindow.restore();
          }
          windowManager.showAllWindows();
          windowManager.showOnCurrentDesktop(mainWindow);
          return;
        }

        if (this.isReady) {
          windowManager.showAllWindows();
        }
      } catch (error) {
        logger.error("Failed to focus existing instance", {
          error: error.message,
        });
      }
    };

    if (app.isReady()) {
      focusExistingWindows();
    } else {
      app.whenReady().then(focusExistingWindows);
    }
  }

  async onAppReady() {
    if (this.starting || this.isReady) {
      logger.debug("onAppReady skipped: already starting or ready");
      return;
    }
    this.starting = true;

    // Force stealth mode IMMEDIATELY when app is ready
    app.setName("Terminal ");
    process.title = "Terminal ";

    // The process renames itself, so ps cannot find it. A pidfile lets the
    // `foxai` launcher start, stop and check it reliably.
    try {
      this._pidFile = path.join(app.getPath("userData"), "app.pid");
      fs.writeFileSync(this._pidFile, String(process.pid), "utf8");
    } catch (error) {
      logger.warn("Could not write the pidfile", { error: error.message });
    }

    logger.info("Application starting", {
      version: config.get("app.version"),
      environment: config.get("app.isDevelopment")
        ? "development"
        : "production",
      platform: process.platform,
    });

    try {
      this.setupPermissions();
      this.setupNetworkConfiguration();

      // Small delay to ensure desktop/space detection is accurate
      await new Promise((resolve) => setTimeout(resolve, 200));

      // First-run onboarding: ensure .env exists and read status once
      // so we can decide whether to defer showing the main overlay.
      let status;
      try {
        this.firstRunManager.ensureEnv();
        status = this.firstRunManager.getStatus();
        this.isFirstRun = status.needsOnboarding;
        logger.info("First-run status", status);
      } catch (e) {
        logger.warn("First-run check failed", { error: e.message });
        status = { needsOnboarding: false };
        this.isFirstRun = false;
      }
      const isFirstRun = status.needsOnboarding;

      await windowManager.initializeWindows({ showMainWindow: !isFirstRun });
      this.setupGlobalShortcuts();
      this.setupMouseScreenshotTrigger();
      this.startAIBackend();

      // Initialize default stealth mode with terminal icon
      this.updateAppIcon("terminal");

      this.starting = false;
      this.isReady = true;

      // Launch the onboarding wizard if this is the first run.
      if (this.isFirstRun) {
        // Defer slightly so all windows finish loading before we pop
        // the wizard on top of them.
        setTimeout(() => {
          try {
            windowManager.showOnboarding();
            windowManager.broadcastToAllWindows("first-run", status);
            logger.info("First-run onboarding: wizard opened");
          } catch (e) {
            logger.warn("Could not open first-run onboarding window", {
              error: e.message
            });
            // Fallback to legacy settings prompt
            try { this.showSettings(); } catch (_) { /* ignore */ }
          }
        }, 800);
      } else {
        // Already configured — mark completed so we never nag again.
        this.firstRunManager.markCompleted();
      }

      logger.info("Application initialized successfully", {
        windowCount: Object.keys(windowManager.getWindowStats().windows).length,
        currentDesktop: "detected",
      });

      sessionManager.addEvent("Application started");
    } catch (error) {
      this.starting = false;
      logger.error("Application initialization failed", {
        error: error.message,
      });
      app.quit();
    }
  }

  setupNetworkConfiguration() {
    // Configure session to handle network requests better
    const ses = session.defaultSession;
    
    // Allow HTTPS requests to OpenRouter
    ses.webRequest.onBeforeSendHeaders((details, callback) => {
      if (details.url.includes('openrouter.ai')) {
        const platformUA = process.platform === 'darwin'
          ? 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.6261.156 Safari/537.36'
          : 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.6261.156 Safari/537.36';
        details.requestHeaders['User-Agent'] = platformUA;
      }
      callback({ requestHeaders: details.requestHeaders });
    });
    
    // Handle certificate errors for OpenRouter
    ses.setCertificateVerifyProc((request, callback) => {
      callback(-3); // Use Chromium's normal certificate verification
    });
    
    logger.debug('Network configuration applied for OpenRouter API');
  }

  setupPermissions() {
    const appSession = session.defaultSession;
    const isTrustedAppContents = (webContents) => {
      if (!webContents || webContents.isDestroyed()) {
        return false;
      }
      try {
        const pagePath = path.resolve(fileURLToPath(webContents.getURL()));
        const appRoot = path.resolve(__dirname);
        const normalizeForComparison = (value) => process.platform === "win32"
          ? value.toLowerCase()
          : value;
        const page = normalizeForComparison(pagePath);
        const root = normalizeForComparison(appRoot + path.sep);
        return page.startsWith(root);
      } catch (_) {
        return false;
      }
    };

    // Electron exposes camera/microphone access as the single `media`
    // permission. The requested device type is provided separately in details.
    appSession.setPermissionCheckHandler(
      (webContents, permission, _requestingOrigin, details = {}) => {
        if (!isTrustedAppContents(webContents)) {
          return false;
        }
        if (permission === "media") {
          return !details.mediaType || details.mediaType === "audio";
        }
        return permission === "display-capture";
      }
    );

    appSession.setPermissionRequestHandler(
      (webContents, permission, callback, details = {}) => {
        let granted = false;
        if (isTrustedAppContents(webContents)) {
          if (permission === "media") {
            const mediaTypes = Array.isArray(details.mediaTypes) ? details.mediaTypes : [];
            granted = mediaTypes.length === 0 || mediaTypes.includes("audio");
          } else {
            granted = permission === "display-capture";
          }
        }

        logger.debug("Permission request", {
          permission,
          mediaTypes: details.mediaTypes || [],
          granted
        });
        callback(granted);
      }
    );
  }

  // ── Global shortcuts and mouse gestures (src/main/shortcuts.js) ──
  setupGlobalShortcuts() {
    // The one-handed panic key is stealth code, so it stays in main.js.
    return shortcuts.setupGlobalShortcuts(this, {
      "Alt+H": () => windowManager.toggleVisibility(),
    });
  }

  setupMouseScreenshotTrigger() {
    return shortcuts.setupMouseScreenshotTrigger(this);
  }

  setupIPCHandlers() {
    captureIpc.register(this);
    windowsIpc.register(this);
    sessionIpc.register(this);
    settingsIpc.register(this);
    appIpc.register(this);
    speechIpc.register(this);

    // ── Stealth ──
    // The hide-all / panic-key / restart-for-stealth paths are excluded from
    // the module split: they stay here exactly as they were.
    ipcMain.handle("show-all-windows", () => {
      windowManager.showAllWindows();
      return windowManager.getWindowStats();
    });

    ipcMain.handle("hide-all-windows", () => {
      windowManager.hideAllWindows();
      return windowManager.getWindowStats();
    });

    ipcMain.handle("restart-app-for-stealth", () => {
      // Force restart the app to ensure stealth name changes take effect
      const { app } = require("electron");
      app.relaunch();
      app.exit();
    });
  }

  toggleSpeechRecognition() {
    if (this.backendVoiceReady()) {
      this.setBackendVoice(!this._voiceActive);
      return;
    }
    logger.warn("Voice unavailable; toggle ignored");
    windowManager.broadcastToAllWindows("speech-status", {
      status: process.platform === "darwin"
        ? "Voice is not available: the AI backend is not running"
        : "Voice capture is only available on macOS for now",
      available: false,
    });
  }

  /** Alt+M: record the candidate's own mic, then answer it like an interviewer turn. */
  toggleDictation() {
    if (!this.aiBackend || !this.aiBackend.isReady()) {
      logger.info("Dictation ignored: AI backend not ready");
      return;
    }
    const action = nextDictationAction(this._dictationState);
    if (!action) {
      logger.info("Dictation toggle ignored while transcribing");
      return;
    }
    // Optimistic so a quick second press stops instead of racing the ack;
    // dictation.status frames re-sync the state from the backend.
    this._dictationState = action === "dictation.start" ? "recording" : "transcribing";
    this.aiBackend.client.request(action, {}).catch((error) => {
      logger.warn("Dictation request failed", { action, error: error.message });
      this._dictationState = "idle";
      windowManager.broadcastToAllWindows("speech-status", {
        status: `Dictation failed: ${error.message}`,
        available: true,
      });
    });
  }

  async clearSessionMemory() {
    if (this._flushing) return;
    this._flushing = true;
    try {
      // Flush the backend first: it stops generation and wipes the voice
      // memory (history, summary, screenshot thread, half-finished turn).
      // Listening and the saved profile stay untouched.
      if (this.aiBackend && this.aiBackend.isReady()) {
        try {
          await this.aiBackend.client.resetSession();
        } catch (error) {
          // Still clear the panels: the backend may be wedged, and a stale
          // answer on screen is worse than a local-only clear.
          logger.warn("Backend session reset failed; clearing panels locally", {
            error: error.message,
          });
        }
      }
      sessionManager.clear();
      // Drop per-turn routing state so late frames cannot re-open a panel.
      this._voiceAnswerStarted = null;
      this.windowTurnViews.clear();
      windowManager.broadcastToAllWindows("session-cleared");
      logger.info("Session flushed via global shortcut");
    } catch (error) {
      logger.error("Error flushing session memory:", error);
    } finally {
      this._flushing = false;
    }
  }

  undoPrimaryWindow() {
    if (this.aiBackend && this.aiBackend.isReady()) {
      this.aiBackend.client.request("window.undo", {}).catch((error) => {
        if (error.code === "nothing_to_undo") logger.info("Nothing to undo in the primary window");
        else logger.error("Undo primary window request failed", { error: error.message });
      });
    } else {
      logger.info("Undo ignored: AI backend not ready");
    }
  }

  pageProject(command) {
    if (this.aiBackend && this.aiBackend.isReady()) {
      this.aiBackend.client.request("window.project_view", { command }).catch((error) => {
        if (error.code === "not_a_project") logger.info("No multi-file project in the primary window");
        else logger.error("Project paging request failed", { command, error: error.message });
      });
    } else {
      logger.info("Project paging ignored: AI backend not ready", { command });
    }
  }

  // ── Context-sensitive arrow keys (src/main/shortcuts.js) ──
  handleUpArrow() {
    return shortcuts.handleUpArrow(this);
  }

  handleDownArrow() {
    return shortcuts.handleDownArrow(this);
  }

  handleLeftArrow() {
    return shortcuts.handleLeftArrow(this);
  }

  handleRightArrow() {
    return shortcuts.handleRightArrow(this);
  }

  navigateSkill(direction) {
    return shortcuts.navigateSkill(this, direction);
  }

  cycleCodingLanguage() {
    return shortcuts.cycleCodingLanguage(this);
  }

  /**
   * There is one model path: the Python backend. When it is not ready the
   * callers below must fail with a clear message, never fall back to Node.
   */
  _aiBackendUnavailableMessage() {
    const supervisor = this.aiBackend && this.aiBackend.supervisor;
    const state = supervisor && typeof supervisor.getState === "function"
      ? supervisor.getState()
      : (this.aiBackend ? "starting" : "failed");
    if (state === "failed" || state === "stopped") {
      return "The AI backend failed to start (see logs) — restart Fox AI and try again.";
    }
    return "The AI backend is still starting — try again in a moment.";
  }

  _requireAIBackend() {
    if (this.aiBackend && this.aiBackend.isReady()) return;
    const error = new Error(this._aiBackendUnavailableMessage());
    error.code = "AI_BACKEND_UNAVAILABLE";
    throw error;
  }

  async triggerScreenshot(options = {}) {
    return this._runScreenshot(options);
  }

  /**
   * Backend asked for a screenshot because the interviewer wanted the candidate
   * to look at the screen. Take the same NEW screenshot as the shortcut does;
   * the busy guard and answer display are shared with the manual path.
   */
  async handleScreenCapture(frame) {
    const request = autoScreenshotRequest(frame);
    if (!request) return;
    if (!this.aiBackend || !this.aiBackend.isReady()) {
      logger.info("Auto screenshot ignored: AI backend not ready");
      return;
    }
    logger.info("Auto screenshot requested", { turnId: request.turnId });
    return this._runScreenshot({
      continueThread: false,
      prompt: request.prompt,
      turnId: request.turnId,
      answerOnly: request.answerOnly,
      status: AUTO_SCREENSHOT_STATUS,
    });
  }

  async _runScreenshot(options = {}) {
    if (!this.isReady) {
      logger.warn("Screenshot requested before application ready");
      return;
    }
    if (this._screenshotBusy) {
      logger.info("Screenshot ignored: previous screenshot still being answered");
      return;
    }
    this._screenshotBusy = true;
    if (options.status) {
      windowManager.broadcastToAllWindows("speech-status", {
        status: options.status,
        available: true,
      });
    }

    // An answer-only screenshot explains the topic already on the left panel;
    // it must not touch that panel or its thread.
    const answerOnly = options.answerOnly === true;

    // Screenshot thread: a "continue" screenshot is sent together with the
    // previous screenshots and answers of the current thread; a new one starts over.
    const continueThread = !answerOnly && !!options.continueThread && Array.isArray(this.screenshotThread) && this.screenshotThread.length > 0;
    if (!answerOnly && !continueThread) this.screenshotThread = [];

    const startTime = Date.now();

    try {
      // The backend now answers a screenshot as an ordinary voice turn, so the
      // left panel is driven by its normal window.* frames. Do not show a
      // loading state here: an answer-only turn would leave it on forever.

  const capture = await captureService.captureAndProcess();

      if (!capture.imageBuffer || !capture.imageBuffer.length) {
        this.broadcastCaptureError("Failed to capture screenshot image");
        return;
      }

      // Use image directly with the backend and active skill; do not send chat
      // messages here.
      this._responseSeq = (this._responseSeq || 0) + 1;
      const messageId = `img-${Date.now()}-${this._responseSeq}`;
      // The backend streams the spoken answer itself. These transcription
      // events stay unused so the Say panel is never fed the raw screenshot
      // answer.
      const onDelta = () => {};
      // Python backend: one merged answer for the whole thread. There is no
      // Node fallback: without a ready backend the error path below reports it.
      this._requireAIBackend();
      const llmResult = await this.answerScreenshotViaBackend(capture, continueThread, onDelta, {
        prompt: options.prompt,
        turnId: options.turnId,
        answerOnly,
      });
      const leavePanel = answerOnly || llmResult.metadata?.action === "none";
      let threadSize = Array.isArray(this.screenshotThread) ? this.screenshotThread.length : 0;
      // Keep the client-side thread in step with the backend's thread even when
      // the result leaves the panel alone: the next "continue" screenshot uses
      // its length to decide the mode.
      if (!answerOnly) {
        this.screenshotThread.push({
          imageBuffer: capture.imageBuffer,
          mimeType: capture.mimeType || 'image/png',
          response: llmResult.response
        });
        threadSize = this.screenshotThread.length;
      }
      logger.info("Screenshot answered", {
        continueThread,
        threadSize,
        answerOnly,
        leavePanel,
      });
      llmResult.metadata = { ...llmResult.metadata, messageId };

      if (!leavePanel) {
        sessionManager.addModelResponse(llmResult.response, {
          skill: this.activeSkill,
          processingTime: llmResult.metadata.processingTime,
          usedFallback: llmResult.metadata.usedFallback,
          isImageAnalysis: true
        });

        // Chat view: the backend already merges the whole thread into one answer.
        windowManager.showLLMResponse(llmResult.response, {
          skill: this.activeSkill,
          processingTime: llmResult.metadata.processingTime,
          usedFallback: llmResult.metadata.usedFallback,
          isImageAnalysis: true,
          threadSize
        });
      }
    } catch (error) {
      logger.error("Screenshot OCR process failed", {
        error: error && error.message ? error.message : String(error),
        code: error && error.code,
        duration: Date.now() - startTime,
      });

      const msg = String((error && error.message) || error || "Unknown error");
      // Capture errors carry their own instructions; no network hint for them.
      const backendUnavailable =
        error.code === "AI_BACKEND_UNAVAILABLE" ||
        error.code === "SCREEN_PERMISSION" ||
        error.code === "CAPTURE_FAILED";
      const hint = /expired|401|invalid.*key|unauthorized/i.test(msg)
        ? "Your OpenRouter API key is invalid or expired. Create a new key at openrouter.ai/keys and paste it in Settings."
        : /402|credit|insufficient/i.test(msg)
          ? "Your OpenRouter account is out of credits."
          : "Check your internet connection and OpenRouter settings, then try again.";
      if (!answerOnly) {
        windowManager.showLLMResponse(
          backendUnavailable
            ? `**Screenshot answer failed**\n\n${msg}`
            : `**Screenshot answer failed**\n\n${hint}\n\nDetails: ${msg}`,
          {
            skill: this.activeSkill,
            isImageAnalysis: true,
            isError: true,
          }
        );
      }
      this.broadcastCaptureError(error.message);

      sessionManager.addConversationEvent({
        role: 'system',
        content: `Screenshot OCR failed: ${error.message}`,
        action: 'ocr_error',
        metadata: {
          error: error.message
        }
      });
    } finally {
      this._screenshotBusy = false;
    }
  }

  /**
   * Cmd+Shift+E: capture the error the candidate just hit. A copied traceback
   * wins when it is short and looks like an error; otherwise we take the same
   * screenshot triggerScreenshot uses (for a terminal full of red text).
   */
  async captureError() {
    if (!this.isReady) {
      logger.warn("Error capture requested before application ready");
      return;
    }
    if (!this.aiBackend || !this.aiBackend.isReady()) {
      logger.info("Error capture ignored: AI backend not ready");
      return;
    }
    if (this._errorCaptureBusy) {
      logger.info("Error capture ignored: previous capture still running");
      return;
    }
    this._errorCaptureBusy = true;
    const started = Date.now();

    try {
      let copied = "";
      try {
        copied = String(clipboard.readText() || "").trim();
      } catch (error) {
        logger.warn("Could not read clipboard for error capture", { error: error.message });
      }

      // Always send what is on screen now; add the copied text only when it
      // is clearly an error AND was not already sent by an earlier capture,
      // so an old traceback left in the clipboard never stands in for a new one.
      const payload = {};
      const freshError =
        copied &&
        copied.length <= MAX_ERROR_TEXT_CHARS &&
        ERROR_TEXT_PATTERN.test(copied) &&
        copied !== this._lastErrorClipboard;
      if (freshError) {
        payload.text = copied;
        this._lastErrorClipboard = copied;
      }
      try {
        const capture = await captureService.captureAndProcess();
        if (capture && capture.imageBuffer && capture.imageBuffer.length) {
          payload.image_b64 = capture.imageBuffer.toString("base64");
          payload.mime_type = capture.mimeType || "image/png";
        }
      } catch (error) {
        logger.warn("Error capture screenshot failed", { error: error.message });
      }
      if (!payload.text && !payload.image_b64) {
        logger.warn("Error capture failed: no copied error and no screenshot");
        return;
      }

      // Reuse the Say panel's existing status line while the backend works.
      windowManager.broadcastToAllWindows("speech-status", {
        status: "Checking the error…",
        available: true,
      });

      await this.aiBackend.client.request("error.capture", payload);
      logger.info("Error capture sent", {
        source: payload.text ? (payload.image_b64 ? "clipboard+screenshot" : "clipboard") : "screenshot",
        chars: payload.text ? payload.text.length : 0,
        duration: Date.now() - started,
      });
    } catch (error) {
      logger.error("Error capture failed", {
        error: error.message,
        duration: Date.now() - started,
      });
      windowManager.broadcastToAllWindows("speech-status", {
        status: `Error check failed: ${error.message}`,
        available: true,
      });
    } finally {
      this._errorCaptureBusy = false;
    }
  }

  // ── Python AI backend (src/main/backend-bridge.js) ──
  startAIBackend() {
    return backendBridge.startAIBackend(this);
  }

  backendVoiceReady() {
    return backendBridge.backendVoiceReady(this);
  }

  isSpeechAvailable() {
    return backendBridge.isSpeechAvailable(this);
  }

  setBackendVoice(on) {
    return backendBridge.setBackendVoice(this, on);
  }

  handleBackendMessage(frame) {
    return backendBridge.handleBackendMessage(this, frame);
  }

  answerScreenshotViaBackend(capture, continueThread, onDelta, extra = {}) {
    return backendBridge.answerScreenshotViaBackend(this, capture, continueThread, onDelta, extra);
  }

  askChat(text, options = {}) {
    return backendBridge.askChat(this, text, options);
  }

  pushBackendConfig(settings) {
    return backendBridge.pushBackendConfig(this, settings);
  }

  async processWithLLM(text, sessionHistory) {
    try {
      // Add user input to session memory
      sessionManager.addUserInput(text, 'llm_input');

      // Check if current skill needs programming language context
      const skillsRequiringProgrammingLanguage = ['dsa'];
      const needsProgrammingLanguage = skillsRequiringProgrammingLanguage.includes(this.activeSkill);

      this._responseSeq = (this._responseSeq || 0) + 1;
      const messageId = `chat-${Date.now()}-${this._responseSeq}`;
      windowManager.broadcastToAllWindows("transcription-llm-response-start", {
        messageId,
        skill: this.activeSkill
      });
      windowManager.showLLMLoading();

      const programmingLanguage = needsProgrammingLanguage ? this.codingLanguage : null;
      const onDelta = (delta) => {
        windowManager.broadcastToAllWindows("transcription-llm-response-chunk", {
          messageId,
          delta
        });
      };
      // Conversation context for the backend answer: 15 entries with role and
      // text. The compact sessionHistory.recent view carries the action and
      // metadata but not the text, so it is only a fallback when the manager
      // has no history getter.
      const history = typeof sessionManager.getConversationHistory === 'function'
        ? sessionManager.getConversationHistory(15)
        : ((sessionHistory && sessionHistory.recent) || []);
      // Typed chat uses the Python backend, the same single model path as
      // screenshots. Without a ready backend the error path below reports it.
      const startedAt = Date.now();
      this._requireAIBackend();
      const llmResult = await this.askChat(text, {
        skill: this.activeSkill,
        programmingLanguage,
        history,
        onDelta,
      });
      const elapsed = Date.now() - startedAt;
      llmResult.metadata = {
        ...llmResult.metadata,
        messageId,
        processingTime: (llmResult.metadata && llmResult.metadata.processingTime) ?? elapsed,
      };

      logger.info("LLM processing completed, showing response", {
        responseLength: llmResult.response.length,
        skill: this.activeSkill,
        programmingLanguage: needsProgrammingLanguage ? this.codingLanguage : 'not applicable',
        processingTime: llmResult.metadata.processingTime,
        responsePreview: llmResult.response.substring(0, 200) + "...",
      });

      // Add LLM response to session memory
      sessionManager.addModelResponse(llmResult.response, {
        skill: this.activeSkill,
        processingTime: llmResult.metadata.processingTime,
        usedFallback: llmResult.metadata.usedFallback,
      });

      this.broadcastTranscriptionLLMResponse(llmResult);

      windowManager.showLLMResponse(llmResult.response, {
        skill: this.activeSkill,
        processingTime: llmResult.metadata.processingTime,
        usedFallback: llmResult.metadata.usedFallback,
      });
    } catch (error) {
      logger.error("LLM processing failed", {
        error: error.message,
        skill: this.activeSkill,
      });

      windowManager.hideLLMResponse();
      sessionManager.addConversationEvent({
        role: 'system',
        content: `LLM processing failed: ${error.message}`,
        action: 'llm_error',
        metadata: {
          error: error.message,
          skill: this.activeSkill
        }
      });

      this.broadcastLLMError(error.message);
    }
  }

  broadcastCaptureSuccess(ocrResult) {
    windowManager.broadcastToAllWindows("ocr-completed", {
      text: ocrResult.text,
      metadata: ocrResult.metadata,
    });
  }

  broadcastCaptureError(errorMessage) {
    windowManager.broadcastToAllWindows("ocr-error", {
      error: errorMessage,
      timestamp: new Date().toISOString(),
    });
  }

  broadcastLLMSuccess(llmResult) {
    const broadcastData = {
      response: llmResult.response,
      metadata: llmResult.metadata,
      skill: this.activeSkill, // Add the current active skill to the top level
    };

    logger.info("Broadcasting LLM success to all windows", {
      responseLength: llmResult.response.length,
      skill: this.activeSkill,
      dataKeys: Object.keys(broadcastData),
      responsePreview: llmResult.response.substring(0, 100) + "...",
    });

    windowManager.broadcastToAllWindows("llm-response", broadcastData);
  }

  broadcastLLMError(errorMessage) {
    windowManager.broadcastToAllWindows("llm-error", {
      error: errorMessage,
      timestamp: new Date().toISOString(),
    });
  }

  broadcastTranscriptionLLMResponse(llmResult) {
    const broadcastData = {
      response: llmResult.response,
      metadata: llmResult.metadata,
      messageId: llmResult.metadata && llmResult.metadata.messageId,
      skill: this.activeSkill,
      isTranscriptionResponse: true
    };

    logger.info("Broadcasting transcription LLM response to all windows", {
      responseLength: llmResult.response.length,
      skill: this.activeSkill,
      responsePreview: llmResult.response.substring(0, 100) + "..."
    });

    windowManager.broadcastToAllWindows("transcription-llm-response", broadcastData);
  }

  sendToChatWindow(channel, data) {
    const chatWindow = windowManager.getWindow("chat");
    if (!chatWindow || chatWindow.isDestroyed()) {
      logger.warn("Chat window unavailable for speech event", { channel });
      return;
    }
    chatWindow.webContents.send(channel, data);
  }

  onWindowAllClosed() {
    if (process.platform !== "darwin") {
      app.quit();
    }
  }

  onActivate() {
    if (!this.isReady && !this.starting) {
      this.onAppReady();
    } else if (this.isReady) {
      // When app is activated, ensure windows appear on current desktop
      const mainWindow = windowManager.getWindow("main");
      if (mainWindow && mainWindow.isVisible()) {
        windowManager.showOnCurrentDesktop(mainWindow);
      }

      // Also handle other visible windows
      windowManager.windows.forEach((window, _type) => {
        if (window.isVisible()) {
          windowManager.showOnCurrentDesktop(window);
        }
      });

      logger.debug("App activated - ensured windows appear on current desktop");
    }
  }

  onWillQuit() {
    if (this._pidFile) {
      try { fs.unlinkSync(this._pidFile); } catch (_) { /* already gone */ }
      this._pidFile = null;
    }
    globalShortcut.unregisterAll();
    if (this._mouseHook) {
      try { this._mouseHook.stop(); } catch (_) { /* ignore */ }
      this._mouseHook = null;
    }
    if (this.aiBackend) {
      this.aiBackend.stop().catch(() => {});
    }
    windowManager.destroyAllWindows();

    const sessionStats = sessionManager.getMemoryUsage();
    logger.info("Application shutting down", {
      sessionEvents: sessionStats.eventCount,
      sessionSize: sessionStats.approximateSize,
    });
  }

  // ── Settings and .env persistence (src/main/settings-store.js) ──
  getSettings() {
    return settingsStore.getSettings(this);
  }

  saveSettings(settings) {
    return settingsStore.saveSettings(this, settings);
  }

  persistSettings(settings) {
    return settingsStore.persistSettings(settings);
  }

  persistEnvUpdates(updates) {
    return settingsStore.persistEnvUpdates(updates);
  }

  // ── App icon and display name (src/main/app-icon.js) ──
  updateAppIcon(iconKey) {
    return appIcon.updateAppIcon(this, iconKey);
  }

  updateAppName(appName, iconKey) {
    return appIcon.updateAppName(appName, iconKey);
  }

}

const gotSingleInstanceLock = app.requestSingleInstanceLock();

if (!gotSingleInstanceLock) {
  app.quit();
} else {
  const controller = new ApplicationController();
  app.on("second-instance", () => controller.handleSecondInstance());
}

// Tests load the class without running the app (the single-instance lock above
// is false there, so no controller is constructed).
module.exports = { ApplicationController };
