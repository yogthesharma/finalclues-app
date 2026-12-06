/**
 * Global shortcuts and the global mouse gesture trigger.
 *
 * Every accelerator the app registers lives here, except the stealth panic key
 * that main.js supplies through the extraShortcuts argument.
 */
const { globalShortcut } = require("electron");

const logger = require("../core/logger").createServiceLogger("SHORTCUTS");
const windowManager = require("../managers/window.manager");
const sessionManager = require("../managers/session.manager");
const { createMouseGestureEngine } = require("../core/mouse-gestures");

function setupGlobalShortcuts(ctx, extraShortcuts = {}) {
  const shortcuts = {
    "CommandOrControl+Shift+S": () => ctx.triggerScreenshot({ continueThread: false }),
    "CommandOrControl+Shift+X": () => ctx.triggerScreenshot({ continueThread: true }),
    "CommandOrControl+Shift+E": () => ctx.captureError(),
    "CommandOrControl+Shift+L": () => cycleCodingLanguage(ctx),
    "CommandOrControl+Shift+V": () => windowManager.toggleVisibility(),
    "CommandOrControl+Shift+I": () => windowManager.toggleInteraction(),
    "CommandOrControl+Shift+C": () => windowManager.switchToWindow("chat"),
    "CommandOrControl+Shift+\\": () => ctx.clearSessionMemory(),
    "CommandOrControl+,": () => windowManager.showSettings(),
    "Alt+A": () => windowManager.toggleInteraction(),
    "Alt+R": () => ctx.toggleSpeechRecognition(),
    // Push-to-talk for the candidate's own microphone (press once, press again).
    "Alt+M": () => ctx.toggleDictation(),
    // Multi-file coding answers: page through files without scrolling.
    "Alt+.": () => ctx.pageProject("next_file"),
    "Alt+,": () => ctx.pageProject("prev_file"),
    "Alt+/": () => ctx.pageProject("parent"),
    "Alt+F": () => ctx.pageProject("toggle_mode"),
    "CommandOrControl+Shift+T": () => windowManager.forceAlwaysOnTopForAllWindows(),
    "CommandOrControl+Shift+Z": () => ctx.undoPrimaryWindow(),
    "CommandOrControl+Shift+Alt+T": () => {
      const results = windowManager.testAlwaysOnTopForAllWindows();
      logger.info('Always-on-top test triggered via shortcut', results);
    },
    // Context-sensitive shortcuts based on interaction mode
    "CommandOrControl+Up": () => handleUpArrow(ctx),
    "CommandOrControl+Down": () => handleDownArrow(ctx),
    "CommandOrControl+Left": () => handleLeftArrow(ctx),
    "CommandOrControl+Right": () => handleRightArrow(ctx),
    // Caller-supplied accelerators override the defaults above.
    ...extraShortcuts,
  };

  // Diagram overlay (Cmd+Shift+D) is off unless DIAGRAM_ENABLED=true.
  if (/^(1|true|yes|on)$/i.test(String(process.env.DIAGRAM_ENABLED || ""))) {
    shortcuts["CommandOrControl+Shift+D"] = () => windowManager.toggleDiagram();
  }

  Object.entries(shortcuts).forEach(([accelerator, handler]) => {
    const success = globalShortcut.register(accelerator, handler);
    logger.debug("Global shortcut registered", { accelerator, success });
  });
}

/**
 * Mouse-only control (global, works over any app). Middle = scroll-wheel press.
 *   middle x2 -> new screenshot          middle x3 -> continue screenshot
 *   middle x4 -> show / hide answer      middle x5 -> switch DSA <-> MCQ
 *   hold middle               -> show / hide answer
 *   hold middle + wheel       -> scroll the answer window
 *   hold middle + left click  -> jump to the latest answer
 *   hold middle + right click -> next coding language
 *
 * On some Macs uiohook never reports a middle-button release: the release
 * arrives as a second mousedown, so presses and releases are paired in a
 * toggle state machine (a real button-3 mouseup switches to normal mode).
 * MOUSE_CLICK_GAP_MS: max pause between taps of one burst (default 500).
 * MOUSE_HOLD_MS: press duration that counts as a hold (default 600).
 * MOUSE_GESTURES=off disables all of it.
 */
function setupMouseScreenshotTrigger(ctx) {
  if (/^(0|off|false|no)$/i.test(String(process.env.MOUSE_GESTURES || "on"))) {
    logger.info("Mouse gestures disabled");
    return;
  }
  const gapMs = parseInt(process.env.MOUSE_CLICK_GAP_MS, 10) > 0 ? parseInt(process.env.MOUSE_CLICK_GAP_MS, 10) : 500;
  const holdMs = parseInt(process.env.MOUSE_HOLD_MS, 10) > 0 ? parseInt(process.env.MOUSE_HOLD_MS, 10) : 600;

  let uIOhook;
  try {
    ({ uIOhook } = require("uiohook-napi"));
  } catch (error) {
    logger.warn("Mouse gestures unavailable (uiohook-napi failed to load)", { error: error.message });
    return;
  }

  if (/^(1|true|on)$/i.test(String(process.env.MOUSE_DEBUG || ""))) {
    const t0 = Date.now();
    ["mousedown", "mouseup", "click"].forEach((type) => uIOhook.on(type, (e) => {
      logger.info(`RAWMOUSE ${type} button=${e.button} clicks=${e.clicks} t=${Date.now() - t0}`);
    }));
    uIOhook.on("wheel", (e) => logger.info(`RAWMOUSE wheel rot=${e.rotation} dir=${e.direction} amt=${e.amount} t=${Date.now() - t0}`));
  }

  const gestures = createMouseGestureEngine({
    gapMs,
    holdMs,
    now: () => Date.now(),
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (handle) => clearTimeout(handle),
    actions: {
      newScreenshot: () => ctx.triggerScreenshot({ continueThread: false }),
      continueScreenshot: () => ctx.triggerScreenshot({ continueThread: true }),
      toggleAnswer: () => windowManager.toggleLLMResponse(),
      toggleMode: () => {
        const next = ctx.activeSkill === "mcq" ? "dsa" : "mcq";
        ctx.saveSettings({ activeSkill: next });
        try { sessionManager.setActiveSkill(next); } catch (_) { /* ignore */ }
        logger.info(`Mode switched to ${next.toUpperCase()} by mouse`);
      },
      scroll: ({ dy, x, y }) => windowManager.scrollLLMResponse({ dy, x, y }),
      jumpToLatest: () => windowManager.scrollLLMResponse({ toBottom: true }),
      nextLanguage: () => cycleCodingLanguage(ctx),
      log: (msg) => logger.info(msg),
    },
  });

  uIOhook.on("mousedown", (event) => gestures.onMouseDown(event));
  uIOhook.on("mouseup", (event) => gestures.onMouseUp(event));
  uIOhook.on("wheel", (event) => gestures.onWheel(event));

  try {
    uIOhook.start();
    ctx._mouseHook = uIOhook;
    logger.info("Mouse gestures active", { gapMs, holdMs });
  } catch (error) {
    logger.warn("Could not start global mouse hook (check Accessibility / Input Monitoring permission)", {
      error: error.message
    });
  }
}

function handleUpArrow(ctx) {
  const isInteractive = windowManager.getWindowStats().isInteractive;

  if (isInteractive) {
    // Interactive mode: Navigate to previous skill
    navigateSkill(ctx, -1);
  } else {
    // Non-interactive mode: Move window up
    windowManager.moveBoundWindows(0, -20);
  }
}

function handleDownArrow(ctx) {
  const isInteractive = windowManager.getWindowStats().isInteractive;

  if (isInteractive) {
    // Interactive mode: Navigate to next skill
    navigateSkill(ctx, 1);
  } else {
    // Non-interactive mode: Move window down
    windowManager.moveBoundWindows(0, 20);
  }
}

function handleLeftArrow(_ctx) {
  const isInteractive = windowManager.getWindowStats().isInteractive;

  if (!isInteractive) {
    // Non-interactive mode: Move window left
    windowManager.moveBoundWindows(-20, 0);
  }
  // Interactive mode: Left arrow does nothing
}

function handleRightArrow(_ctx) {
  const isInteractive = windowManager.getWindowStats().isInteractive;

  if (!isInteractive) {
    // Non-interactive mode: Move window right
    windowManager.moveBoundWindows(20, 0);
  }
  // Interactive mode: Right arrow does nothing
}

function navigateSkill(ctx, direction) {
  const availableSkills = [
    "dsa",
    "mcq",
  ];

  const currentIndex = availableSkills.indexOf(ctx.activeSkill);
  if (currentIndex === -1) {
    logger.warn("Current skill not found in available skills", {
      currentSkill: ctx.activeSkill,
      availableSkills,
    });
    return;
  }

  // Calculate new index with wrapping
  let newIndex = currentIndex + direction;
  if (newIndex >= availableSkills.length) {
    newIndex = 0; // Wrap to beginning
  } else if (newIndex < 0) {
    newIndex = availableSkills.length - 1; // Wrap to end
  }

  const newSkill = availableSkills[newIndex];
  ctx.activeSkill = newSkill;

  // Update session manager with the new skill
  sessionManager.setActiveSkill(newSkill);

  logger.info("Skill navigated via global shortcut", {
    from: availableSkills[currentIndex],
    to: newSkill,
    direction: direction > 0 ? "down" : "up",
  });

  // Broadcast the skill change to all windows
  windowManager.broadcastToAllWindows("skill-updated", { skill: newSkill });
}

function cycleCodingLanguage(ctx) {
  const languages = ["python", "cpp", "java", "javascript", "typescript", "rust", "c"];
  const idx = languages.indexOf(String(ctx.codingLanguage || "python"));
  const next = languages[(idx + 1) % languages.length];
  ctx.saveSettings({ codingLanguage: next });
  logger.info(`Coding language switched to ${next}`);
}

module.exports = {
  setupGlobalShortcuts,
  setupMouseScreenshotTrigger,
  handleUpArrow,
  handleDownArrow,
  handleLeftArrow,
  handleRightArrow,
  navigateSkill,
  cycleCodingLanguage,
};
