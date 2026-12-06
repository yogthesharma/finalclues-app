// Builds the Electron BrowserWindow option objects for each overlay window.
// The stealth flags themselves (skipTaskbar / alwaysOnTop /
// visibleOnAllWorkspaces) stay in window.manager.js: this module only spreads
// the baseOptions it is handed and adds the per-type frame/focus options.

/**
 * @param {string} type window key from WindowManager#windowConfigs
 * @param {object} deps
 * @param {object} deps.baseOptions shared options, including stealth flags
 * @param {object} deps.windowConfigs the manager's per-type config table
 * @param {object} deps.config the core config manager (window.* limits)
 * @param {string} [deps.platform] process.platform override for tests
 * @returns {object} options ready for `new BrowserWindow(...)`
 */
function buildWindowOptions(type, { baseOptions, windowConfigs, config, platform = process.platform }) {
  let browserWindowOptions;

  if (type === 'settings') {
    // Completely minimal settings window - no decorations at all
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      transparent: true,
      resizable: false,
      minimizable: false,
      maximizable: false,
      closable: false,
      hasShadow: false,
      backgroundColor: '#00000000',
      level: platform === 'darwin' ? 'floating' : undefined,
      // Additional macOS flags for better always-on-top behavior
      ...(platform === 'darwin' && {
        type: 'panel',
        acceptFirstMouse: true,
        disableAutoHideCursor: true
      })
    };
  } else if (type === 'onboarding') {
    // First-run onboarding wizard — same frameless/panel style as
    // settings, but closable (X button) and slightly larger.
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      transparent: true,
      resizable: false,
      minimizable: false,
      maximizable: false,
      closable: true,
      hasShadow: true,
      backgroundColor: '#00000000',
      level: platform === 'darwin' ? 'floating' : undefined,
      ...(platform === 'darwin' && {
        type: 'panel',
        acceptFirstMouse: true,
        disableAutoHideCursor: true
      })
    };
  } else if (type === 'main') {
    // Main window configuration - fit to content, completely frameless
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      titleBarOverlay: false,
      transparent: true,
      backgroundColor: '#00000000',
      // Allow resizing so users can adjust width; we will lock height in handlers
      resizable: true,
      // Keep the original max width as cap; allow small min width so it can collapse to one icon
      minWidth: 60,
      maxWidth: windowConfigs.main.width,
      minimizable: false,
      maximizable: false,
      closable: false,
      hasShadow: false,
      useContentSize: windowConfigs.main.useContentSize || false,
      thickFrame: false,
      // Mouse-gesture mode: the bar never takes focus and cannot be dragged.
      focusable: false,
      movable: false,
      ...(platform === 'darwin' && {
        titleBarStyle: 'hiddenInset',
        trafficLightPosition: { x: -100, y: -100 },
        acceptFirstMouse: true,
        disableAutoHideCursor: true
      }),
      level: platform === 'darwin' ? 'floating' : undefined,
    };
  } else if (type === 'llmResponse') {
    // LLM Response window - completely frameless, just content
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      transparent: true,
      backgroundColor: '#00000000',
      // Read-only overlay: cannot be dragged or resized, never takes
      // keyboard focus, and is scrolled with the hold-middle + wheel gesture.
      resizable: false,
      movable: false,
      minimizable: false,
      maximizable: false,
      closable: false,
      hasShadow: false,
      thickFrame: false,
      focusable: false,
      ...(platform === 'darwin' && {
        titleBarStyle: 'hiddenInset',
        trafficLightPosition: { x: -100, y: -100 },
        acceptFirstMouse: true
      }),
      level: platform === 'darwin' ? 'floating' : undefined,
    };
  } else if (type === 'diagram') {
    // Read-only diagram overlay: frameless, full work-area panel that never
    // takes keyboard focus from the user's app.
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      transparent: true,
      backgroundColor: '#00000000',
      resizable: false,
      minimizable: false,
      maximizable: false,
      closable: false,
      hasShadow: false,
      thickFrame: false,
      focusable: false,
      ...(platform === 'darwin' && {
        titleBarStyle: 'hiddenInset',
        trafficLightPosition: { x: -100, y: -100 },
        acceptFirstMouse: true
      }),
      level: platform === 'darwin' ? 'floating' : undefined,
    };
  } else if (type === 'chat') {
    // Say panel - a fixed, frameless, read-only script overlay.
    browserWindowOptions = {
      ...baseOptions,
      frame: false,
      titleBarStyle: 'hidden',
      transparent: true,
      resizable: false,
      movable: false,
      minimizable: false,
      maximizable: false,
      closable: false,
      hasShadow: false,
      // Voice/screenshot-only overlay: never takes keyboard focus.
      focusable: false,
      ...(platform === 'darwin' && {
        titleBarStyle: 'hiddenInset',
        trafficLightPosition: { x: -100, y: -100 },
        acceptFirstMouse: true
      }),
      level: platform === 'darwin' ? 'floating' : undefined,
    };
  } else {
    // Other windows (skills)
    browserWindowOptions = {
      ...baseOptions,
      minWidth: config.get('window.minWidth'),
      minHeight: config.get('window.minHeight'),
      maxWidth: config.get('window.maxWidth'),
      maxHeight: config.get('window.maxHeight'),
      frame: true,
      titleBarStyle: 'default',
      transparent: false,
      resizable: true,
      minimizable: false,
      maximizable: true,
      closable: true,
      hasShadow: true,
      level: platform === 'darwin' ? 'floating' : undefined,
    };
  }

  // Windows-specific settings
  if (platform === 'win32') {
    browserWindowOptions = {
      ...browserWindowOptions,
      parent: null,
      modal: false,
      thickFrame: false,
    };
  }

  browserWindowOptions.kiosk = false;
  browserWindowOptions.simpleFullscreen = false;

  return browserWindowOptions;
}

module.exports = { buildWindowOptions };
