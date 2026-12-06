/**
 * Application icon and display-name updates used by the stealth-look settings.
 */
const path = require("path");
const fs = require("fs");
const { app } = require("electron");

const logger = require("../core/logger").createServiceLogger("APP-ICON");
const windowManager = require("../managers/window.manager");

const REPO_ROOT = path.join(__dirname, "..", "..");

function updateAppIcon(ctx, iconKey) {
  try {
    // Icon mapping for available icons in assets/icons folder
    const iconPaths = {
      terminal: "assets/icons/terminal.png",
      activity: "assets/icons/activity.png",
      settings: "assets/icons/settings.png",
    };

    // App name mapping for stealth mode
    const appNames = {
      terminal: "Terminal ",
      activity: "Activity Monitor ",
      settings: "System Settings ",
    };

    const iconPath = iconPaths[iconKey];
    const appName = appNames[iconKey];

    if (!iconPath) {
      logger.error("Invalid icon key", { iconKey });
      return { success: false, error: "Invalid icon key" };
    }

    const fullIconPath = path.resolve(REPO_ROOT, iconPath);

    if (!fs.existsSync(fullIconPath)) {
      logger.error("Icon file not found", {
        iconKey,
        iconPath: fullIconPath,
      });
      return { success: false, error: "Icon file not found" };
    }

    // Set app icon for dock/taskbar
    if (process.platform === "darwin") {
      // macOS - update dock icon (only if dock is available)
      if (app.dock) {
        app.dock.setIcon(fullIconPath);

        // Force dock refresh with multiple attempts
        const retryDockIcon = () => {
          try { app.dock.setIcon(fullIconPath); } catch (_) { /* dock may not exist */ }
        };
        setTimeout(retryDockIcon, 100);
        setTimeout(retryDockIcon, 500);
      }
    } else {
      // Windows/Linux - update window icons
      windowManager.windows.forEach((window) => {
        if (window && !window.isDestroyed()) {
          window.setIcon(fullIconPath);
        }
      });
    }

    // Update app name for stealth mode
    updateAppName(ctx, appName, iconKey);

    logger.info("App icon and name updated successfully", {
      iconKey,
      appName,
      iconPath: fullIconPath,
      platform: process.platform,
      fileExists: fs.existsSync(fullIconPath),
    });

    ctx.appIcon = iconKey;
    return { success: true };
  } catch (error) {
    logger.error("Failed to update app icon", {
      error: error.message,
      stack: error.stack,
    });
    return { success: false, error: error.message };
  }
}

function updateAppName(ctx, appName, iconKey) {
  try {
    // Force update process title for Activity Monitor stealth - CRITICAL
    process.title = appName;

    // Set app name in dock (macOS) - this affects the dock and Activity Monitor
    if (process.platform === "darwin") {
      // Multiple attempts to ensure the name sticks
      app.setName(appName);

      // Clear dock badge and reset
      if (app.dock) {
        app.dock.setBadge("");
        // Force dock refresh
        setTimeout(() => {
          app.dock.setIcon(
            path.resolve(REPO_ROOT, `assets/icons/${iconKey}.png`)
          );
        }, 50);
      }
    }

    // Set app user model ID for Windows taskbar grouping (Windows only)
    if (process.platform === "win32") {
      app.setAppUserModelId(`${appName.trim()}-${iconKey}`);
    }

    // Update all window titles to match the new app name
    const windows = windowManager.windows;
    windows.forEach((window) => {
      if (window && !window.isDestroyed()) {
        // Use stealth name for all windows
        const stealthTitle = appName.trim();
        window.setTitle(stealthTitle);
      }
    });

    // Multiple force refreshes with increasing delays
    const refreshTimes = [50, 100, 200, 500];
    refreshTimes.forEach((delay) => {
      setTimeout(() => {
        process.title = appName;
        if (process.platform === "darwin") {
          app.setName(appName);
          // Force update bundle display name
          if (app.getName() !== appName) {
            app.setName(appName);
          }
        }
      }, delay);
    });

    logger.info("App name updated for stealth mode", {
      appName,
      processTitle: process.title,
      appGetName: app.getName(),
      iconKey,
      platform: process.platform,
    });
  } catch (error) {
    logger.error("Failed to update app name", { error: error.message });
  }
}

module.exports = { updateAppIcon, updateAppName };
