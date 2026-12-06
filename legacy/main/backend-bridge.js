/**
 * Bridge to the Python AI backend.
 *
 * Owns backend startup, the config pushes that follow a settings change, the
 * screenshot request path and the frame.type -> handler dispatch table for the
 * frames the backend sends back.
 */
const path = require("path");

const logger = require("../core/logger").createServiceLogger("BACKEND");
const windowManager = require("../managers/window.manager");
const sessionManager = require("../managers/session.manager");
const { createBackend } = require("../backend");
const {
  dictationStatusText,
  dictationStateFromStatus,
  formatDictationTranscript,
} = require("../core/dictation");

const REPO_ROOT = path.join(__dirname, "..", "..");

/**
 * Where backend/, prompts/ and native/ live, plus extra env for the backend.
 * From the repo that is the checkout itself. In a packaged app the code sits
 * inside app.asar, which uv and Python cannot read, so electron-builder copies
 * those folders into Contents/Resources (see "extraResources" in package.json)
 * and the venv goes to userData instead of the read-only bundle.
 */
function backendLocation() {
  let app;
  try {
    ({ app } = require("electron"));
  } catch (_) {
    // Not running under Electron (unit tests): use the checkout.
  }
  if (!app || !app.isPackaged || !process.resourcesPath) {
    return { repoRoot: REPO_ROOT, env: {} };
  }
  return {
    repoRoot: process.resourcesPath,
    env: {
      UV_PROJECT_ENVIRONMENT: path.join(app.getPath("userData"), "backend-venv"),
      PYTHONDONTWRITEBYTECODE: "1",
      UV_FROZEN: "1",
    },
  };
}

/**
 * Start the Python AI backend in the background. Model calls only work once it
 * is ready; a failure is logged and surfaced by the screenshot/chat callers.
 */
function startAIBackend(ctx) {
  if (ctx.aiBackend) return;
  try {
    const { repoRoot, env } = backendLocation();
    ctx.aiBackend = createBackend({ repoRoot, env, logger });
    ctx.aiBackend.client.on("message", (frame) => ctx.handleBackendMessage(frame));
    ctx.aiBackend.client.on("close", () => {
      if (ctx._voiceActive) {
        ctx._voiceActive = false;
        windowManager.handleRecordingStopped();
      }
    });
    ctx.aiBackend
      .start()
      .then((info) => {
        logger.info("AI backend ready", { port: info.port, version: info.version });
        ctx.speechAvailable = ctx.isSpeechAvailable();
        windowManager.broadcastToAllWindows("speech-availability", { available: ctx.speechAvailable });
        // Dev/testing: start listening right away.
        if (process.env.FOXAI_AUTOSTART_VOICE === "1" && ctx.backendVoiceReady()) {
          ctx.setBackendVoice(true);
        }
      })
      .catch((error) => logger.warn("AI backend failed to start", { error: error.message }));
  } catch (error) {
    logger.warn("AI backend could not be created", { error: error.message });
    ctx.aiBackend = null;
  }
}

function backendVoiceReady(ctx) {
  return process.platform === "darwin" && !!(ctx.aiBackend && ctx.aiBackend.isReady());
}

function isSpeechAvailable(ctx) {
  return ctx.backendVoiceReady();
}

/** Start or stop listening to the other person (system audio) in the backend. */
async function setBackendVoice(ctx, on) {
  try {
    if (on) {
      windowManager.showChatWindow();
      await ctx.aiBackend.client.request("voice.start", { language: "en" });
    } else {
      await ctx.aiBackend.client.request("voice.stop", {});
    }
  } catch (error) {
    logger.error("Voice toggle failed", { error: error.message });
    windowManager.broadcastToAllWindows("speech-status", {
      status: `Voice failed: ${error.message}`,
      available: true,
    });
  }
}


/**
 * Backend frames are mapped onto the chat window's existing events. One
 * handler per frame.type; unknown frames are ignored.
 */
const FRAME_HANDLERS = {
  "voice.status"(ctx, frame) {
    const active = frame.state === "starting" || frame.state === "listening";
    if (active && !ctx._voiceActive) windowManager.handleRecordingStarted({ source: "system-audio" });
    if (!active && ctx._voiceActive) windowManager.handleRecordingStopped();
    ctx._voiceActive = active;
    if (frame.state !== "starting") {
      windowManager.broadcastToAllWindows("speech-status", {
        status: frame.message || frame.state,
        available: true,
      });
    }
    logger.info("Voice status", { state: frame.state, message: frame.message });
  },

  "dictation.status"(ctx, frame) {
    ctx._dictationState = dictationStateFromStatus(frame.state);
    if (frame.state === "recording") {
      ctx._dictationTurnId = null;
      ctx._dictationPendingText = null;
      ctx._dictationSeq += 1;
    }
    const status = dictationStatusText(frame);
    if (status) {
      windowManager.broadcastToAllWindows("speech-status", {
        status,
        available: true,
      });
    }
    if (frame.state === "done" && frame.text) {
      // Show the candidate's own words in the faint line before the normal
      // chat.answer frames for the injected turn arrive.
      const text = String(frame.text);
      ctx._dictationPendingText = text;
      ctx._dictationTurnId = `dict-${Date.now()}-${ctx._dictationSeq}`;
      ctx.sendToChatWindow("transcript-partial", {
        turn_id: ctx._dictationTurnId,
        text: formatDictationTranscript(text),
      });
    }
    logger.info("Dictation status", {
      state: frame.state,
      chars: frame.text ? String(frame.text).length : 0,
    });
  },

  "transcript.segment"(ctx, frame) {
    sessionManager.addUserInput(frame.text, "speech");
    // turn_id lets the Say panel start a fresh interviewer line for each new
    // turn instead of appending every segment of every turn (batch STT).
    ctx.sendToChatWindow("transcription-received", {
      text: frame.text,
      turn_id: frame.turn_id,
    });
  },

  "transcript.partial"(ctx, frame) {
    // Live, incomplete text for the current interviewer turn: the say
    // panel replaces its faint transcript line with this text.
    ctx.sendToChatWindow("transcript-partial", {
      turn_id: frame.turn_id,
      text: String(frame.text || ""),
    });
  },

  "transcript.turn_end"(ctx, frame) {
    // A merged turn is re-answered under the same turn id: forget that its
    // answer already started so the Say panel gets a fresh start event and
    // does not append the new answer to the cut-off old one.
    if (frame.merged && ctx._voiceAnswerStarted === frame.turn_id) {
      ctx._voiceAnswerStarted = null;
    }
    // A dictation turn arrives right after dictation.status "done". When
    // the backend gives us its real turn id, move the "You:" line onto it
    // so it stays keyed to the answer that follows.
    if (ctx._dictationPendingText && frame.text === ctx._dictationPendingText) {
      ctx._dictationTurnId = frame.turn_id;
      ctx._dictationPendingText = null;
      ctx.sendToChatWindow("transcript-partial", {
        turn_id: frame.turn_id,
        text: formatDictationTranscript(frame.text),
      });
    }
    logger.info("Voice turn ended", {
      reason: frame.reason,
      ignored: frame.ignored,
      merged: frame.merged,
      recited: !!frame.recited,
      chars: frame.text.length,
    });
  },

  "chat.answer.delta"(ctx, frame) {
    if (!ctx._voiceAnswerStarted || ctx._voiceAnswerStarted !== frame.turn_id) {
      ctx._voiceAnswerStarted = frame.turn_id;
      windowManager.broadcastToAllWindows("transcription-llm-response-start", {
        messageId: frame.turn_id,
        skill: ctx.activeSkill,
      });
    }
    windowManager.broadcastToAllWindows("transcription-llm-response-chunk", {
      messageId: frame.turn_id,
      delta: frame.delta,
    });
  },

  "chat.answer.done"(ctx, frame) {
    ctx._voiceAnswerStarted = null;
    sessionManager.addModelResponse(frame.text, {
      skill: ctx.activeSkill,
      usedFallback: frame.used_fallback,
      source: "voice",
    });
    logger.info("Voice answer", { latencyMs: frame.latency_ms, model: frame.model });
    ctx.broadcastTranscriptionLLMResponse({
      response: frame.text,
      metadata: {
        messageId: frame.turn_id,
        model: frame.model,
        usedFallback: frame.used_fallback,
        latencyMs: frame.latency_ms,
      },
    });
  },

  "screen.capture"(ctx, frame) {
    // The interviewer asked to see what is on screen. Fire-and-forget: the
    // screenshot runs through the same path as a manual capture.
    ctx.handleScreenCapture(frame).catch((error) => {
      logger.error("Auto screenshot failed", { error: error.message });
    });
  },

  "chat.answer.error"(ctx, frame) {
    ctx._voiceAnswerStarted = null;
    // The say panel dims the current script on cancellation and shows a
    // short error line for real failures.
    ctx.sendToChatWindow("script-error", {
      code: frame.code,
      message: frame.message,
    });
    if (frame.code !== "cancelled") {
      windowManager.broadcastToAllWindows("speech-status", {
        status: `Answer failed: ${frame.message}`,
        available: true,
      });
    }
  },

  "window.start"(ctx, frame) {
    logger.info("Window start", {
      window: frame.window,
      action: frame.action,
      view: frame.view,
      turn_id: frame.turn_id,
      confidence: frame.confidence,
      title: frame.title,
    });
    if (frame.window === "primary") {
      // Remember the view for this turn: project answers are rendered by
      // the backend itself on window.done, so their deltas are ignored.
      ctx.windowTurnViews.set(frame.turn_id, frame.view);
      if (ctx.windowTurnViews.size > 64) {
        ctx.windowTurnViews.delete(ctx.windowTurnViews.keys().next().value);
      }
      if (frame.view === "project") {
        windowManager.showLLMLoading();
      }
      // For normal answers we deliberately leave the previous content in
      // place until the first delta (or the done event) arrives.
    }
    // "secondary" windows are ignored: only two panels exist now.
  },

  "window.delta"(ctx, frame) {
    if (frame.window !== "primary") return;
    if (ctx.windowTurnViews.get(frame.turn_id) === "project") return;
    windowManager.appendLLMResponse(frame.delta, {
      turnId: frame.turn_id,
      action: frame.action,
      title: frame.title,
    });
  },

  "window.done"(ctx, frame) {
    if (frame.window !== "primary") return;
    ctx.windowTurnViews.delete(frame.turn_id);
    windowManager.showLLMResponse(frame.markdown, {
      skill: ctx.activeSkill,
      isVoiceWindow: true,
      title: frame.title,
      turnId: frame.turn_id,
      final: true,
    });
    if (typeof sessionManager.addModelResponse === "function") {
      sessionManager.addModelResponse(frame.markdown, {
        source: "voice-primary",
      });
    }
  },

  "window.error"(ctx, frame) {
    if (frame.window !== "primary") return;
    ctx.windowTurnViews.delete(frame.turn_id);
    if (frame.code === "nothing_to_undo" || frame.code === "not_a_project") {
      logger.info("Nothing to undo in the primary window");
      return;
    }
    if (frame.code !== "cancelled") {
      windowManager.broadcastToAllWindows("speech-status", {
        status: `Answer failed: ${frame.message}`,
        available: true,
      });
      // Do not leave the overlay stuck on its loading state.
      windowManager.showLLMResponse(`**Answer failed**\n\n${frame.message}`, {
        skill: ctx.activeSkill,
        isError: true,
      });
    }
  },

  "window.focus"(_ctx, frame) {
    // The interviewer asked about one diagram node: highlight it in place.
    windowManager.focusLLMNode(frame.node || "");
  },

  "window.close"(_ctx, _frame) {
    // Both panels stay open; a backend close request is ignored.
  },
};

function handleBackendMessage(ctx, frame) {
  const handler = FRAME_HANDLERS[frame.type];
  if (handler) handler(ctx, frame);
}

async function answerScreenshotViaBackend(ctx, capture, continueThread, onDelta, extra = {}) {
  try {
    const result = await ctx.aiBackend.client.addScreenshot({
      mode: continueThread ? "continue" : "new",
      imageBuffer: capture.imageBuffer,
      mimeType: capture.mimeType || "image/png",
      skill: ctx.activeSkill,
      programmingLanguage: ctx.codingLanguage || null,
      prompt: extra.prompt,
      turnId: extra.turnId,
      answerOnly: extra.answerOnly === true,
      onDelta,
    });
    return {
      response: result.text,
      metadata: {
        processingTime: result.processing_ms,
        usedFallback: !!result.used_fallback,
        model: result.model,
        threadSize: result.thread_size,
        action: result.action,
      },
    };
  } catch (error) {
    const code = error.code ? ` [${error.code}]` : "";
    throw new Error(`${error.message || "AI backend request failed"}${code}`, { cause: error });
  }
}

/**
 * Session-manager conversation events -> the protocol's chat history items.
 *
 * System messages and empty content are dropped, content is trimmed,
 * `model`/`assistant` become assistant and every other role is a user turn.
 * Order is preserved.
 */
function mapSessionHistory(events) {
  if (!Array.isArray(events)) return [];
  return events
    .filter((event) => {
      return event &&
        event.role !== "system" &&
        event.content &&
        typeof event.content === "string" &&
        event.content.trim().length > 0;
    })
    .map((event) => ({
      role: event.role === "model" || event.role === "assistant" ? "assistant" : "user",
      content: event.content.trim(),
    }));
}

/**
 * Typed chat through the Python backend: the same model path as screenshots
 * (skill prompt, conversation context, streaming OpenRouter client). Returns
 * `{ response, metadata }`, the shape processWithLLM broadcasts.
 */
async function askChat(
  ctx,
  text,
  { skill, programmingLanguage, history, onDelta } = {}
) {
  const activeSkill = skill || ctx.activeSkill;
  try {
    const result = await ctx.aiBackend.client.askChat({
      text,
      skill: activeSkill,
      programmingLanguage,
      history: mapSessionHistory(history),
      onDelta,
    });
    return {
      response: result.text,
      metadata: {
        skill: activeSkill,
        programmingLanguage: programmingLanguage || null,
        model: result.model,
        usedFallback: !!result.used_fallback,
        streamed: true,
      },
    };
  } catch (error) {
    const code = error.code ? ` [${error.code}]` : "";
    throw new Error(`${error.message || "AI backend request failed"}${code}`, {
      cause: error,
    });
  }
}

function pushBackendConfig(ctx, settings) {
  if (!ctx.aiBackend || !ctx.aiBackend.isReady()) return;
  const cfg = {};
  if (settings.openrouter_api_key !== undefined) cfg.openrouter_api_key = settings.openrouter_api_key;
  if (settings.model) cfg.model = settings.model;
  if (settings.fallback_model) cfg.fallback_model = settings.fallback_model;
  if (settings.workspace_dir !== undefined) cfg.workspace_dir = settings.workspace_dir;
  cfg.programming_language = ctx.codingLanguage || "python";
  if (Object.keys(cfg).length === 0) return;
  ctx.aiBackend.client
    .updateConfig(cfg)
    .catch((error) => logger.warn("Failed to push settings to AI backend", { error: error.message }));
}

module.exports = {
  startAIBackend,
  backendVoiceReady,
  isSpeechAvailable,
  setBackendVoice,
  handleBackendMessage,
  answerScreenshotViaBackend,
  askChat,
  mapSessionHistory,
  pushBackendConfig,
  FRAME_HANDLERS,
};
