/**
 * Settings persistence for the main process.
 *
 * Owns the .env location (the single file dotenv loads at startup and that the
 * onboarding wizard writes to), the provider-neutral settings snapshot the
 * settings UI reads, and the in-memory + .env updates saveSettings applies.
 */
const path = require("path");
const fs = require("fs");
const { app } = require("electron");

// ── Resolve a stable .env location ──
// In packaged builds process.cwd() is unstable and frequently read-only
// (NSIS install dir, AppImage mount, .app bundle), so the canonical config
// lives in Electron's userData directory. We still prefer an existing
// project-local .env in development (npm start) so the dev workflow is
// unchanged. Both onboarding (FirstRunManager) and persistEnvUpdates() write
// to this same path so settings survive restarts on every platform.
function resolveEnvPath() {
  try {
    const userDataEnv = path.join(app.getPath("userData"), ".env");
    const projectEnv = path.join(process.cwd(), ".env");
    // Prefer a project .env only when it already exists and userData has none
    // (i.e. a developer running from the repo). Otherwise use userData.
    if (!fs.existsSync(userDataEnv) && fs.existsSync(projectEnv)) {
      return projectEnv;
    }
    return userDataEnv;
  } catch (_) {
    // On packaged macOS builds, process.cwd() may be inside a read-only .app
    // bundle. Fall back to userData so .env writes never fail.
    try {
      return path.join(app.getPath("userData"), ".env");
    } catch {
      return path.join(process.cwd(), ".env");
    }
  }
}
const ENV_PATH = resolveEnvPath();
require("dotenv").config({ path: ENV_PATH });

// Format a value for a single .env line. Newlines are collapsed to spaces and
// backslashes are kept verbatim (doubling them corrupts Windows paths on the
// next load). Values containing whitespace, a double-quote, or a leading '#'
// are wrapped in single quotes so dotenv parses them as one token — essential
// for values like Windows paths with spaces.
function formatEnvValue(raw) {
  const v = String(raw).replace(/[\r\n]+/g, " ").trim();
  if (!/[\s"#]/.test(v)) return v;
  if (!v.includes("'")) return `'${v}'`;
  // Rare: value already contains a single quote — fall back to double quotes.
  return `"${v.replace(/"/g, '\\"')}"`;
}

const logger = require("../core/logger").createServiceLogger("SETTINGS");
const openrouterCheck = require("../services/openrouter-check");
const windowManager = require("../managers/window.manager");

function getSettings(ctx) {
  // Surface every value the settings UI can edit, reading the live source
  // of truth (process.env) so the UI shows exactly what the running app is
  // using. Empty strings are returned rather than skipped so the UI can
  // distinguish "unset" from "stale value from a previous load".
  return {
    codingLanguage: ctx.codingLanguage || "python",
    activeSkill: ctx.activeSkill || "dsa",
    appIcon: ctx.appIcon || "terminal",
    selectedIcon: ctx.appIcon || "terminal",
    windowGap: windowManager.windowGap,

    openrouterKey: process.env.OPENROUTER_API_KEY || "",
    openrouterModel: process.env.OPENROUTER_MODEL || "",
    openrouterFallbackModel: process.env.OPENROUTER_FALLBACK_MODEL || "",
    workspaceDir: process.env.FOXAI_WORKSPACE || "",

    speechAvailable: ctx.isSpeechAvailable()
  };
}

function saveSettings(ctx, settings) {
  try {
    // ── In-memory updates + window broadcasts ──
    if (settings.codingLanguage) {
      ctx.codingLanguage = settings.codingLanguage;
      windowManager.broadcastToAllWindows("coding-language-changed", {
        language: settings.codingLanguage,
      });
      if (ctx.aiBackend && ctx.aiBackend.isReady()) {
        ctx.aiBackend.client
          .updateConfig({ programming_language: ctx.codingLanguage })
          .catch(() => { /* best effort: the next voice session picks it up */ });
      }
    }
    if (settings.activeSkill) {
      ctx.activeSkill = settings.activeSkill;
      windowManager.broadcastToAllWindows("skill-updated", {
        skill: settings.activeSkill,
      });
    }
    if (settings.appIcon) {
      ctx.appIcon = settings.appIcon;
    }
    if (settings.selectedIcon) {
      ctx.appIcon = settings.selectedIcon;
      ctx.updateAppIcon(settings.selectedIcon);
    }
    if (settings.windowGap !== undefined) {
      const gap = Number(settings.windowGap);
      if (Number.isFinite(gap)) windowManager.setWindowGap(gap);
    }

    // ── Persist provider / API-key fields back to .env ──
    // The settings UI is now the source of truth for these values.
    // Writing to .env ensures they survive app restarts and are picked
    // up the next time the app boots.
    const envUpdates = {};
    const openrouterKey = settings.openrouterKey;
    if (openrouterKey !== undefined) {
      envUpdates.OPENROUTER_API_KEY = openrouterKey;
    }
    if (settings.openrouterModel !== undefined) {
      envUpdates.OPENROUTER_MODEL = settings.openrouterModel;
    }
    if (settings.openrouterFallbackModel !== undefined) {
      envUpdates.OPENROUTER_FALLBACK_MODEL = settings.openrouterFallbackModel;
    }
    if (settings.workspaceDir !== undefined) {
      envUpdates.FOXAI_WORKSPACE = settings.workspaceDir;
    }

    const persistedKeys = ctx.persistEnvUpdates(envUpdates);

    // Workspace sync can be turned on/off or redirected mid-session.
    if (settings.workspaceDir !== undefined) {
      ctx.pushBackendConfig({ workspace_dir: settings.workspaceDir });
    }

    // If an OpenRouter setting was just saved, refresh the key/connection
    // checker so the new key/model picks up immediately. Without this, the
    // test-connection button in the onboarding wizard fails with
    // "Service not initialized" because the checker was first created
    // at app startup, before any key was set.
    const llmSettingsChanged = openrouterKey !== undefined ||
      settings.openrouterModel !== undefined ||
      settings.openrouterFallbackModel !== undefined;
    if (llmSettingsChanged) {
      try {
        openrouterCheck.initializeClient();
        logger.info("OpenRouter check reinitialized after settings update");
        ctx.pushBackendConfig({
          openrouter_api_key: openrouterKey,
          model: settings.openrouterModel,
          fallback_model: settings.openrouterFallbackModel,
        });
      } catch (e) {
        logger.warn("Failed to reinitialize OpenRouter check after settings update", {
          error: e.message
        });
      }
    }

    logger.info("Settings saved successfully", {
      ...settings,
      persistedEnvKeys: persistedKeys
    });
    return { success: true, persistedEnvKeys: persistedKeys };
  } catch (error) {
    logger.error("Failed to save settings", { error: error.message });
    return { success: false, error: error.message };
  }
}

function persistSettings(settings) {
  // You can extend this to save to a file or database
  // For now, we'll just keep them in memory
  logger.debug("Settings persisted", settings);
}

/**
 * Write key=value pairs to the project's .env file. Existing keys are
 * replaced in-place; new keys are appended. Comments and unrelated lines
 * are preserved. Uses an atomic write (temp file + rename) so a crash
 * mid-write cannot corrupt .env.
 *
 * @param {Object<string, string>} updates - keys to upsert
 * @returns {string[]} keys that were actually persisted
 */
function persistEnvUpdates(updates) {
  if (!updates || typeof updates !== "object") return [];
  const keys = Object.keys(updates);
  if (keys.length === 0) return [];

  // Single source of truth — the same file dotenv loaded at startup and that
  // FirstRunManager reads/writes (userData in packaged builds, project .env
  // in dev). Writing to process.cwd() here would silently diverge.
  const envPath = ENV_PATH;

  let existing;
  try {
    existing = fs.readFileSync(envPath, "utf8");
  } catch (_) {
    // .env doesn't exist yet — we'll create one from scratch
    existing = "";
  }

  const existingLines = existing.length > 0 ? existing.split(/\r?\n/) : [];
  const updated = new Set();
  const outLines = [];

  for (const line of existingLines) {
    // Match "KEY=" (with optional whitespace) but skip comment lines
    const m = line.match(/^\s*([A-Z0-9_]+)\s*=/);
    if (m && Object.prototype.hasOwnProperty.call(updates, m[1])) {
      const key = m[1];
      outLines.push(`${key}=${formatEnvValue(updates[key])}`);
      updated.add(key);
    } else {
      outLines.push(line);
    }
  }

  // Append any keys that weren't already present
  for (const key of keys) {
    if (!updated.has(key)) {
      outLines.push(`${key}=${formatEnvValue(updates[key])}`);
      updated.add(key);
    }
  }

  // Update process.env so the running app picks up the new values
  // immediately (and so the settings UI reads the same source of truth).
  for (const key of keys) {
    process.env[key] = String(updates[key]);
  }

  const newContent = outLines.join("\n");
  try {
    const tmpPath = envPath + ".tmp";
    fs.writeFileSync(tmpPath, newContent, "utf8");
    fs.renameSync(tmpPath, envPath);
  } catch (e) {
    logger.error("Failed to persist .env updates", {
      error: e.message,
      keys
    });
    return [];
  }

  logger.info("Persisted .env updates", { keys: Array.from(updated) });
  return Array.from(updated);
}

module.exports = {
  ENV_PATH,
  resolveEnvPath,
  formatEnvValue,
  getSettings,
  saveSettings,
  persistSettings,
  persistEnvUpdates,
};
