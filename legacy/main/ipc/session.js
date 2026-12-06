/**
 * Session IPC: memory queries, typed chat, skill prompts and the active skill.
 */

const { ipcMain } = require("electron");

const logger = require("../../core/logger").createServiceLogger("IPC-SESSION");
const sessionManager = require("../../managers/session.manager");
const windowManager = require("../../managers/window.manager");
const { promptLoader } = require("../../../prompt-loader");

/** Register this module's IPC handlers on the given controller. */
function register(ctx) {
  ipcMain.handle("get-session-history", () => {
    return sessionManager.getOptimizedHistory();
  });

  ipcMain.handle("clear-session-memory", () => {
    sessionManager.clear();
    windowManager.broadcastToAllWindows("session-cleared");
    return { success: true };
  });

  ipcMain.handle("send-chat-message", async (event, text) => {
    // Add chat message to session memory
    sessionManager.addUserInput(text, 'chat');
    logger.debug('Chat message added to session memory', { textLength: text.length });

    // Typed messages need the full skill pipeline (with history context),
    // NOT the voice "intelligent filter" pipeline. Voice keeps its filter
    // behaviour; typed chat goes through processWithLLM so it gets real
    // answers using the active skill prompt and recent conversation history.
    (async () => {
      try {
        const sessionHistory = sessionManager.getOptimizedHistory();
        await ctx.processWithLLM(text, sessionHistory);
      } catch (error) {
        logger.error("Failed to process chat message with LLM", {
          error: error.message,
          text: text.substring(0, 100)
        });
      }
    })();

    return { success: true };
  });

  ipcMain.handle("get-skill-prompt", (event, skillName) => {
    try {
      return promptLoader.getSkillPrompt(skillName);
    } catch (error) {
      logger.error("Failed to get skill prompt", { skillName, error: error.message });
      return null;
    }
  });

  ipcMain.handle("update-active-skill", (event, skill) => {
    ctx.activeSkill = skill;
    windowManager.broadcastToAllWindows("skill-changed", { skill });
    return { success: true };
  });

  // Handle update skill
  ipcMain.on("update-skill", (event, skill) => {
    ctx.activeSkill = skill;
    windowManager.broadcastToAllWindows("skill-updated", { skill });
  });
}

module.exports = { register };
