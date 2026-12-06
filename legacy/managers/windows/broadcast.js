// Send helpers shared by the window manager. They take the manager's window
// map as an argument so the coordination state stays in window.manager.js.

function createBroadcast({ logger }) {
  function broadcastToAllWindows(windows, channel, data) {
    const windowStates = {};

    windows.forEach((window, type) => {
      if (!window.isDestroyed()) {
        window.webContents.send(channel, data);
        windowStates[type] = {
          isVisible: window.isVisible(),
          isDestroyed: window.isDestroyed(),
          hasWebContents: !!window.webContents
        };
      } else {
        windowStates[type] = { isDestroyed: true };
      }
    });

    logger.info('Broadcast sent to all windows', {
      channel,
      windowCount: windows.size,
      windowStates,
      dataKeys: data ? Object.keys(data) : [],
      // Fixed: Check for 'content' instead of 'response' to match actual data structure
      dataPreview: data && data.content ? data.content.substring(0, 50) + '...' :
                   data && data.response ? data.response.substring(0, 50) + '...' : 'No response'
    });
  }

  function broadcastSkillChange(windows, skill) {
    windows.forEach((window, _type) => {
      if (!window.isDestroyed()) {
        window.webContents.send('skill-changed', { skill });
      }
    });

    logger.info('Skill change broadcasted to all windows', {
      skill,
      windowCount: windows.size
    });
  }

  return { broadcastToAllWindows, broadcastSkillChange };
}

module.exports = { createBroadcast };
