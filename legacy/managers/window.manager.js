const { BrowserWindow, screen, desktopCapturer, shell, globalShortcut } = require('electron');
const logger = require('../core/logger').createServiceLogger('WINDOW');
const config = require('../core/config');
const { computePanelLayout, roundBounds: roundLayoutBounds } = require('./panel-layout');
const { buildWindowOptions } = require('./windows/window-factory');
const { createBroadcast } = require('./windows/broadcast');
const { createContentSizing } = require('./windows/content-sizing');
const { createWindowBinding } = require('./windows/binding');

const broadcast = createBroadcast({ logger });
const contentSizing = createContentSizing({ logger });
const windowBinding = createWindowBinding({ logger });

// Windows restored by showAllWindows (Cmd+Shift+V / Alt+H, end of screen share).
const SHOW_ALL_TYPES = new Set(['llmResponse', 'chat', 'diagram', 'main']);

class WindowManager {
  constructor() {
    this.windows = new Map();
    this.activeWindow = 'main';
    this.isInteractive = true; // default to interactive so windows are clickable/drag-able
    // The command bar (main window, index.html) stays created but is hidden;
    // the two overlay panels are positioned from the display work area alone.
    this.commandBarEnabled = /^(1|true|yes|on)$/i.test(String(process.env.COMMAND_BAR || ''));
    // Set when the user hides everything (Cmd+Shift+V / Alt+H). While set, new
    // answers, transcripts and screenshots update the panels in the background
    // but never pop them back on screen, until the user shows them again.
    this.userHidden = false;
    this.isVisible = false;
    this.currentDisplay = null;
    this.screenWatcher = null;
    this.desktopWatcher = null;
    this.lastActiveSpace = null;
    this.screenCaptureAvailabilityWatcher = null;
    this.isScreenBeingShared = false;
    this.wasVisibleBeforeSharing = false;
    this.screenCaptureStatus = {
      available: null,
      lastError: null,
      lastCheckedAt: null
    };
    this.isCheckingScreenCaptureStatus = false;
    this.isInitialized = false;
    this.isInitializing = false;
    this.isRecording = false;
    this.diagramVisible = false;
    // The context panel is only shown once it has something to display; the
    // say panel is always part of the two-panel overlay.
    this.llmHasContent = false;
    this._diagramWindowPromise = null;
    this._diagramShowPromise = null;
    this._diagramShowSeq = 0;
    this._diagramShortcutAccels = [];
    
    // Add debouncing to prevent excessive operations
    this.lastEnforceTime = 0;
    this.enforceDebounceMs = 1000; // Only enforce once per second
    this.focusLocked = false; // Prevent focus loops
    
    // Window binding properties
    this.bindWindows = true; // Enable window binding by default
    this.windowGap = 10; // Small gap between windows
    this.boundWindowsPosition = { x: 0, y: 0 }; // Track position of bound windows
    
    const envOpacity = parseFloat(process.env.DIAGRAM_OPACITY);
    this.diagramOpacity = Number.isFinite(envOpacity) ? Math.max(0.2, Math.min(1, envOpacity)) : 0.75;

    // Background alpha shared by both panels (CSS variable --panel-alpha).
    const envPanelOpacity = parseFloat(process.env.PANEL_OPACITY);
    this.panelOpacity = Number.isFinite(envPanelOpacity)
      ? Math.max(0.1, Math.min(1, envPanelOpacity))
      : 0.3;

    this.windowConfigs = {
      main: {
        width: 520,
        height: 35,
        useContentSize: true,
        file: 'index.html',
        title: 'Fox AI'
      },
      chat: {
        width: 500,
        height: 700,
        file: 'chat.html',
        title: 'Chat'
      },
      llmResponse: {
        width: 720,
        height: 800,
        file: 'llm-response.html',
        title: 'AI Response',
        alwaysOnTop: true
      },
      diagram: {
        width: 1200,
        height: 800,
        file: 'diagram.html',
        title: 'Diagram',
        alwaysOnTop: true
      },
      settings: {
        width: 400,
        height: 380,
        file: 'settings.html',
        title: 'Settings',
        frame: false,
        titleBarStyle: 'hidden',
        transparent: true,
        skipTaskbar: true,
        resizable: false,
        minimizable: false,
        maximizable: false,
        closable: false,
        alwaysOnTop: true,
        visibleOnAllWorkspaces: true,
        fullscreenable: false
      },
      onboarding: {
        width: 560,
        height: 680,
        file: 'onboarding.html',
        title: 'Welcome to Fox AI',
        frame: false,
        titleBarStyle: 'hidden',
        transparent: true,
        skipTaskbar: true,
        resizable: false,
        minimizable: false,
        maximizable: false,
        closable: true,
        alwaysOnTop: true,
        visibleOnAllWorkspaces: true,
        fullscreenable: false
      }
    };

    this.init();
  }

  init() {
    // ... existing initialization code ...
  }

  async initializeWindows(options = {}) {
    const { showMainWindow = true } = options;
    if (this.isInitialized || this.isInitializing) {
      logger.warn('Windows already initialized or initializing');
      return;
    }

    this.isInitializing = true;
    logger.info('Initializing application windows', { showMainWindow });
    
    try {
      // Pass autoShow so the main window doesn't flash visible during
      // first-run onboarding before the user has configured API keys.
      await this.createMainWindow({ autoShow: showMainWindow });
      await this.createChatWindow();
      await this.createLLMResponseWindow();
      await this.createSettingsWindow();

      this.setupWindowEventHandlers();
      this.setupScreenTracking();

      // Both panels exist and the active display is known: lock them into the
      // fixed two-panel layout at startup (independent of the main window).
      this.applyPanelLayout();
      this.setupScreenCaptureAvailabilityWatcher();

      // Make windows interactive by default so they are not click-through
      this.setInteractive(true);
      
      // Optionally show the main window (deferred during onboarding)
      if (showMainWindow) {
        await this.showMainWindow();
      }
      
      this.isInitialized = true;
      this.isInitializing = false;
      logger.info('All windows initialized successfully');
    } catch (error) {
      this.isInitializing = false;
      logger.error('Failed to initialize windows', { error: error.message });
      throw error;
    }
  }

  async showMainWindow() {
    const mainWindow = this.windows.get('main');
    if (!mainWindow) return;
    
    // Immediate always-on-top enforcement for main window
    if (process.platform === 'darwin') {
      try {
        mainWindow.setAlwaysOnTop(true, 'screen-saver', 2);
      } catch {
        mainWindow.setAlwaysOnTop(true, 'floating', 2);
      }
    } else {
      mainWindow.setAlwaysOnTop(true);
    }
    
    // Wait for app to fully initialize and detect current desktop
    await new Promise((resolve) => setTimeout(resolve, 100));
    this.showOnCurrentDesktop(mainWindow);
    
    // Additional enforcement after showing
    await new Promise((resolve) => setTimeout(resolve, 200));
    if (!mainWindow.isDestroyed()) {
      if (process.platform === 'darwin') {
        try {
          mainWindow.setAlwaysOnTop(true, 'screen-saver', 2);
        } catch {
          mainWindow.setAlwaysOnTop(true, 'floating', 2);
        }
      } else {
        mainWindow.setAlwaysOnTop(true);
      }
    }
    
    this.isVisible = true;
    logger.info('Main window displayed');
    // Notify renderer to refresh speech availability
    mainWindow.webContents.send('main-window-shown', {});
  }

  async createMainWindow(options = {}) {
    const { autoShow = true } = options;
    if (this.windows.has('main')) {
      return this.windows.get('main');
    }
    const window = await this.createWindow('main', false); // Don't show during creation
    this.windows.set('main', window);

    // Always-on-top must be set even when we're deferring the visual
    // show — it persists into the future showOnCurrentDesktop call.
    if (process.platform === 'darwin') {
      try {
        window.setAlwaysOnTop(true, 'screen-saver', 2);
      } catch {
        window.setAlwaysOnTop(true, 'floating', 2);
      }
    } else {
      window.setAlwaysOnTop(true);
    }

    // Only auto-show when explicitly allowed (e.g. not during first-run
    // onboarding). The single entry point for showing the overlay is
    // `showMainWindow()` — callers control timing via the flag below.
    if (autoShow) {
      // Wait for app to fully initialize and detect current desktop
      setTimeout(() => {
        this.showOnCurrentDesktop(window);
        // Additional enforcement after showing
        setTimeout(() => {
          if (!window.isDestroyed()) {
            if (process.platform === 'darwin') {
              try {
                window.setAlwaysOnTop(true, 'screen-saver', 2);
              } catch {
                window.setAlwaysOnTop(true, 'floating', 2);
              }
            } else {
              window.setAlwaysOnTop(true);
            }
          }
        }, 200);
      }, 100);
    }

    return window;
  }

  async createChatWindow() {
    if (this.windows.has('chat')) {
      return this.windows.get('chat');
    }
    const window = await this.createWindow('chat');
    this.windows.set('chat', window);
    window.hide();
    return window;
  }

  async createLLMResponseWindow() {
    if (this.windows.has('llmResponse')) {
      return this.windows.get('llmResponse');
    }
    const window = await this.createWindow('llmResponse');
    this.windows.set('llmResponse', window);
    
    // Add console message listener to see renderer logs in main process
    window.webContents.on('console-message', (event, level, message, _line, _sourceId) => {
      if (message.includes('LLM-RESPONSE')) {
        logger.info(`[RENDERER] ${message}`);
      }
    });
    
    window.hide();
    return window;
  }

  async createDiagramWindow() {
    if (this.windows.has('diagram')) {
      return this.windows.get('diagram');
    }
    // Guard against two rapid shortcut presses creating two windows.
    if (this._diagramWindowPromise) {
      return this._diagramWindowPromise;
    }

    this._diagramWindowPromise = (async () => {
      const window = await this.createWindow('diagram');
      this.windows.set('diagram', window);

      window.on('closed', () => {
        logger.debug('Diagram window closed');
        this.windows.delete('diagram');
        this._diagramShowSeq++;
        this.diagramVisible = false;
        this.unregisterDiagramShortcuts();
      });

      window.hide();
      return window;
    })();

    try {
      return await this._diagramWindowPromise;
    } finally {
      this._diagramWindowPromise = null;
    }
  }

  async createSettingsWindow() {
    if (this.windows.has('settings')) {
      return this.windows.get('settings');
    }
    const window = await this.createWindow('settings');
    this.windows.set('settings', window);
    window.hide();
    return window;
  }

  async createWindow(type, showOnCreate = false) {
    const windowConfig = this.windowConfigs[type];
    if (!windowConfig) {
      throw new Error(`Unknown window type: ${type}`);
    }

    // Base options
    const baseOptions = {
      width: windowConfig.width,
      height: windowConfig.height,
      webPreferences: {
        ...config.get('window.webPreferences'),
        nodeIntegration: false,
        contextIsolation: true,
        backgroundThrottling: false,
        devTools: true, // Enable DevTools for debugging
      },
      show: false, // Never show during creation, use showOnCurrentDesktop instead
      // Overlay types opt out of focus individually below; settings and
      // onboarding stay focusable because the user types into them. No
      // `type: 'panel'` on overlays: it would disturb the transparent /
      // always-on-top / visibleOnAllWorkspaces setup.
      title: windowConfig.title,
      skipTaskbar: true,
      alwaysOnTop: true,
      visibleOnAllWorkspaces: true,
      fullscreenable: false,
      // Platform-specific always-on-top settings
      ...(process.platform === 'darwin' && {
        level: 'floating' // Start with floating level for macOS
      })
    };

    const browserWindowOptions = buildWindowOptions(type, {
      baseOptions,
      windowConfigs: this.windowConfigs,
      config,
    });

  const window = new BrowserWindow(browserWindowOptions);

    // External links (GitHub, the website, Google AI Studio, etc.) must open in
    // the user's real browser, never inside the frameless overlay windows.
    // Deny any in-app window.open and hand http(s) URLs to the OS browser, and
    // block the current window from navigating away to an external site.
    window.webContents.setWindowOpenHandler(({ url }) => {
      if (/^https?:\/\//i.test(url)) {
        shell.openExternal(url);
      }
      return { action: 'deny' };
    });
    window.webContents.on('will-navigate', (event, url) => {
      if (/^https?:\/\//i.test(url) && url !== window.webContents.getURL()) {
        event.preventDefault();
        shell.openExternal(url);
      }
    });

  // Send the shared background alpha as soon as the renderer has loaded.
    if (type === 'llmResponse' || type === 'chat') {
      window.webContents.on('did-finish-load', () => this.sendPanelOpacity(window));
    }

  // Load the HTML file
    await window.loadFile(windowConfig.file);

  // Position the window
    this.positionWindow(window, type);
    
  // Apply simplified stealth measures
    this.applyStealthMeasures(window, type);
    
  // Initialize interaction mode based on current state for ALL windows
    if (type === 'llmResponse' || type === 'chat' || type === 'main') {
      // Both overlay panels and the hidden command bar are click-through.
      window.setIgnoreMouseEvents(true);
    } else if (this.isInteractive) {
      window.setIgnoreMouseEvents(false);
    } else {
      window.setIgnoreMouseEvents(true, { forward: true });
    }

    // Horizontal-only resize behavior for main overlay window
    if (type === 'main') {
      try {
        // Small practical minimum width so it can collapse to roughly one icon width
        // Height is managed dynamically; don't lock here to allow programmatic changes
        if (typeof window.setMinimumSize === 'function') {
          // Set a conservative minimum width; height will be adjusted via IPC as needed
          window.setMinimumSize(60, windowConfig.height);
        }

        // Intercept user-initiated resizes to lock height and allow width changes only
        window.on('will-resize', (event, newBounds) => {
          try {
            // Keep current content height; only apply the new width
            const [, currentContentHeight] = window.getContentSize();
            event.preventDefault();
            // Enforce width within min/max bounds
            const minW = 60;
            const maxW = this.windowConfigs.main.width;
            const desiredW = Math.max(minW, Math.min(maxW, Math.round(newBounds.width || minW)));
            window.setContentSize(desiredW, Math.max(1, currentContentHeight));
          } catch {
            // Fallback: lock window height using window size
            try {
              const [, currentWindowHeight] = window.getSize();
              event.preventDefault();
              const minW = 60;
              const maxW = this.windowConfigs.main.width;
              const desiredW = Math.max(minW, Math.min(maxW, Math.round(newBounds.width || minW)));
              window.setSize(desiredW, Math.max(1, currentWindowHeight));
            } catch { /* noop */ }
          }
        });

        // When resized (by user or programmatically), keep bound windows aligned at top
        window.on('resize', () => {
          if (this.bindWindows) {
            this.positionBoundWindows();
          }
        });
      } catch { /* ignore */ }
    }
    
    // Show window on current desktop if requested
    if (showOnCreate) {
      this.showOnCurrentDesktop(window);
    }

    logger.debug('Window created successfully', {
      type,
      title: windowConfig.title,
      dimensions: `${windowConfig.width}x${windowConfig.height}`,
      showOnCreate: showOnCreate
    });

    return window;
  }

  applyStealthMeasures(window, type) {
    // Enhanced always-on-top enforcement for all platforms
    if (process.platform === 'darwin') {
      // macOS: Use native window level constants for maximum effectiveness
      try {
        // Try the most aggressive levels first
        const levels = [
          'screen-saver',    // Highest level
          'pop-up-menu',     // Menu level
          'modal-panel',     // Modal panel level
          'floating',        // Floating level
          'normal'           // Fallback to normal with alwaysOnTop
        ];
        
        let levelSet = false;
        for (const level of levels) {
          try {
            window.setAlwaysOnTop(true, level, 1);
            levelSet = true;
            logger.debug(`Successfully set always-on-top with level: ${level}`, { type });
            break;
          } catch (levelError) {
            logger.debug(`Failed to set level: ${level}`, { error: levelError.message });
          }
        }
        
        if (!levelSet) {
          // Final fallback
          window.setAlwaysOnTop(true);
        }
        
        // Additional macOS-specific enforcement
        setTimeout(() => {
          if (!window.isDestroyed()) {
            try {
              // Force re-application of always-on-top
              window.setAlwaysOnTop(false);
              setTimeout(() => {
                if (!window.isDestroyed()) {
                  window.setAlwaysOnTop(true, 'floating', 1);
                }
              }, 50);
            } catch (error) {
              logger.warn('Error in macOS re-enforcement', { error: error.message });
            }
          }
        }, 200);
        
      } catch (error) {
        logger.warn('Error setting always-on-top for macOS', { error: error.message });
        // Absolute fallback
        window.setAlwaysOnTop(true);
      }
    } else if (process.platform === 'win32') {
      // Windows: Multiple enforcement attempts
      window.setAlwaysOnTop(true);
      
      setTimeout(() => {
        if (!window.isDestroyed()) {
          window.setAlwaysOnTop(true);
        }
      }, 100);
      
      setTimeout(() => {
        if (!window.isDestroyed()) {
          window.setAlwaysOnTop(true);
        }
      }, 500);
      
    } else {
      // Linux and other platforms
      window.setAlwaysOnTop(true);
      
      setTimeout(() => {
        if (!window.isDestroyed()) {
          window.setAlwaysOnTop(true);
        }
      }, 100);
    }

    // Ensure window appears on all workspaces/desktops initially
    window.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });
    
    // Hide from taskbar to maintain stealth
    window.setSkipTaskbar(true);
    
    // Make window undetectable by screen capture (if supported)
    try {
      window.setContentProtection(true);
      if (process.platform === 'linux' && !this._warnedNoContentProtection) {
        this._warnedNoContentProtection = true;
        logger.warn('Screen-capture protection is unavailable on Linux (Electron limitation). The overlay WILL be visible in screen shares. This stealth feature only works on macOS and Windows.');
      }
    } catch {
      logger.debug('Content protection not supported on this platform');
    }
    
    // More aggressive event listeners to maintain always-on-top behavior
    const enforceAlwaysOnTop = () => {
      if (!window.isDestroyed()) {
        try {
          if (process.platform === 'darwin') {
            // Try multiple levels on macOS
            window.setAlwaysOnTop(true, 'floating', 1);
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true, 'screen-saver', 1);
              }
            }, 50);
          } else {
            window.setAlwaysOnTop(true);
          }
        } catch (error) {
          logger.debug('Error in enforceAlwaysOnTop', { error: error.message });
        }
      }
    };
    
    // Event-based enforcement
    window.on('blur', () => {
      setTimeout(enforceAlwaysOnTop, 50);
      setTimeout(enforceAlwaysOnTop, 200);
      setTimeout(enforceAlwaysOnTop, 500);
    });
    
    window.on('show', () => {
      setTimeout(enforceAlwaysOnTop, 50);
      setTimeout(enforceAlwaysOnTop, 200);
    });
    
    window.on('focus', () => {
      setTimeout(enforceAlwaysOnTop, 50);
    });
    
    window.on('restore', () => {
      setTimeout(enforceAlwaysOnTop, 50);
    });
    
    // Periodic enforcement every 3 seconds (more frequent)
    const periodicEnforcement = setInterval(() => {
      if (window.isDestroyed()) {
        clearInterval(periodicEnforcement);
        return;
      }
      enforceAlwaysOnTop();
    }, 3000);
    
    logger.debug('Applied enhanced stealth measures with aggressive always-on-top', {
      type,
      platform: process.platform,
      alwaysOnTop: true,
      visibleOnAllWorkspaces: true,
      skipTaskbar: true
    });
  }

  positionWindow(window, type) {
    const display = this.currentDisplay || screen.getPrimaryDisplay();
    const { x: displayX, y: displayY, width: screenWidth } = display.workArea || display.workAreaSize;

    if (type === 'llmResponse' || type === 'chat') {
      // Panels are positioned from the work area, never from the hidden main
      // window. This runs for each panel as it is created.
      const layout = this.getPanelLayout();
      const bounds = type === 'llmResponse' ? layout.context : layout.say;
      window.setBounds(this.roundBounds(bounds));
      logger.debug('Positioned overlay panel', { type, bounds, display: display.id || 'primary' });
      return;
    }

    const topMargin = 20;
    const [windowWidth] = window.getSize();
    const positions = {
      main: () => ({ x: displayX + 50, y: displayY + topMargin }),
      settings: () => ({ x: displayX + (screenWidth - windowWidth) / 2, y: displayY + topMargin })
    };

    const position = positions[type] ? positions[type]() : { x: displayX + 100, y: displayY + topMargin };
    window.setPosition(position.x, position.y);

    logger.debug('Positioned window at top', {
      type,
      position: `${position.x},${position.y}`,
      topMargin,
      display: display.id || 'primary'
    });
  }

  getPanelLayout() {
    const display = this.currentDisplay || screen.getPrimaryDisplay();
    const area = display.workArea || { x: 0, y: 0, ...display.workAreaSize };
    return computePanelLayout(area);
  }

  roundBounds(bounds) {
    return roundLayoutBounds(bounds);
  }

  /** Apply the fixed two-panel layout to both overlay windows. */
  applyPanelLayout() {
    const layout = this.getPanelLayout();
    [['llmResponse', layout.context], ['chat', layout.say]].forEach(([type, bounds]) => {
      const win = this.windows.get(type);
      if (!win || win.isDestroyed()) return;
      try {
        win.setBounds(this.roundBounds(bounds));
      } catch (error) {
        logger.warn('Failed to apply panel bounds', { type, error: error.message });
      }
    });
    this.boundWindowsPosition = { x: layout.context.x, y: layout.context.y };
    return layout;
  }

  // Kept as an alias: all panel positioning now flows through the fixed layout.
  positionBoundWindows() {
    return this.applyPanelLayout();
  }

  moveBoundWindows(deltaX, deltaY) {
    windowBinding.moveBoundWindows(this, deltaX, deltaY);
  }

  showOnCurrentDesktop(win) {
    if (!win || win.isDestroyed()) return;

    if (this.userHidden && !this.isTypingWindow(win)) {
      // Hidden by the user: keep it hidden (content still updates).
      return;
    }

    if (!this.commandBarEnabled) {
      const mainWin = this.windows.get('main');
      if (mainWin && !mainWin.isDestroyed() && win.id === mainWin.id) {
        if (win.isVisible()) win.hide();
        return;
      }
    }

    // Re-assert the fixed two-panel layout whenever either panel is shown, so
    // a panel can never appear at a stale position (e.g. after a display swap).
    const isPanel = ['llmResponse', 'chat'].some((type) => {
      const w = this.windows.get(type);
      return w && !w.isDestroyed() && w.id === win.id;
    });
    if (isPanel) this.applyPanelLayout();

    const diagramWin = this.windows.get('diagram');
    const isDiagram = diagramWin && !diagramWin.isDestroyed() && win.id === diagramWin.id;
    // Settings and onboarding are the only windows the user types into, so
    // they take focus when opened; every overlay is shown without focus.
    const typingWindow = ['settings', 'onboarding'].some((type) => {
      const w = this.windows.get(type);
      return w && !w.isDestroyed() && w.id === win.id;
    });
    const reveal = () => {
      if (typingWindow) {
        win.show();
        win.focus();
      } else {
        win.showInactive();
      }
    };
    // Overlays are shown without focus on every platform: stealing focus (or
    // switching spaces) is visible to anyone watching a screen share.

    if (process.platform === 'darwin') {
      // macOS: prevent space switching and keep visibility stable. The window
      // is never hidden/re-shown and never focused, so the user's app keeps
      // keyboard focus.
      win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });

      const setMacOSAlwaysOnTop = () => {
        if (win.isDestroyed()) return;
        try {
          win.setAlwaysOnTop(true, 'screen-saver', 2);
        } catch {
          try { win.setAlwaysOnTop(true, 'pop-up-menu', 2); }
          catch { try { win.setAlwaysOnTop(true, 'floating', 2); }
          catch { win.setAlwaysOnTop(true); }}
        }
      };

      setMacOSAlwaysOnTop();

      setTimeout(() => {
        if (win.isDestroyed()) return;
        // A fast hide (or hideAllWindows) may have landed during this delay.
        if (isDiagram && !this.diagramVisible) return;
        reveal();
        setMacOSAlwaysOnTop();
        setTimeout(() => { if (!win.isDestroyed()) setMacOSAlwaysOnTop(); }, 100);
        // Keep overlays visible across workspaces.
        setTimeout(() => {
          if (!win.isDestroyed()) setMacOSAlwaysOnTop();
        }, 300);
      }, 50);
    } else {
      // Linux/Windows
      win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true });
      win.setAlwaysOnTop(true);
      reveal();
      setTimeout(() => {
        if (win.isDestroyed()) return;
        win.setAlwaysOnTop(true);
      }, 500);
    }

    logger.debug('Showing window on current desktop with enhanced always-on-top', {
      platform: process.platform,
      windowId: win.id,
      isDestroyed: win.isDestroyed()
    });
  }
  
  setupWindowEventHandlers() {
    this.windows.forEach((window, type) => {
      window.on('closed', () => {
        logger.debug('Window closed', { type });
        this.windows.delete(type);
      });

      window.on('focus', () => {
        this.activeWindow = type;
        logger.debug('Window focused', { type });
      });

      // SIMPLIFIED blur handler - no aggressive re-focusing
      window.on('blur', () => {
        // Only log, don't force focus back
        logger.debug('Window blurred', { type });
      });

      window.on('show', () => {
        logger.debug('Window shown', { type });
      });

      window.on('hide', () => {
        logger.debug('Window hidden', { type });
      });

      // Handle window minimize attempts
      window.on('minimize', (event) => {
        event.preventDefault();
        logger.debug('Prevented window minimize', { type });
      });

      window.on('restore', () => {
        // Simplified restore handling
        logger.debug('Window restored', { type });
      });
    });
  }

  setupScreenCaptureAvailabilityWatcher() {
    // Avoid screencast portal errors on Linux/Wayland by disabling periodic detection
    if (process.platform === 'linux') {
      logger.info('Skipping screen capture availability watcher on Linux to avoid portal screencast errors');
      return;
    }

    if (this.screenCaptureAvailabilityWatcher) {
      clearInterval(this.screenCaptureAvailabilityWatcher);
    }

    // This is only a capture availability probe. desktopCapturer.getSources()
    // cannot tell whether another app is currently sharing the screen.
    this.screenCaptureAvailabilityWatcher = setInterval(async () => {
      await this.checkScreenCaptureAvailability();
    }, 5000); // Check every 5 seconds instead of 1

    logger.info('Screen capture availability watcher initialized');
  }

  async checkScreenCaptureAvailability() {
    if (this.isCheckingScreenCaptureStatus) {
      logger.debug('Skipping overlapping screen capture availability check');
      return;
    }

    this.isCheckingScreenCaptureStatus = true;
    const previousAvailability = this.screenCaptureStatus.available;
    const checkedAt = new Date().toISOString();

    try {
      await desktopCapturer.getSources({
        types: ['screen', 'window'],
        thumbnailSize: { width: 1, height: 1 }
      });

      this.screenCaptureStatus = {
        available: true,
        lastError: null,
        lastCheckedAt: checkedAt
      };

      if (previousAvailability === false) {
        logger.info('Screen capture enumeration recovered');
      }
    } catch (error) {
      this.screenCaptureStatus = {
        available: false,
        lastError: error.message,
        lastCheckedAt: checkedAt
      };

      const logContext = {
        error: error.message,
        isScreenBeingShared: this.isScreenBeingShared
      };

      if (previousAvailability === false) {
        logger.debug('Screen capture enumeration still unavailable', logContext);
      } else {
        logger.warn('Screen capture enumeration unavailable; leaving screen sharing mode unchanged', logContext);
      }
    } finally {
      this.isCheckingScreenCaptureStatus = false;
    }
  }

  startScreenSharingMode() {
    if (!this.isScreenBeingShared) {
      this.isScreenBeingShared = true;
      this.wasVisibleBeforeSharing = this.isVisible;
      this.handleScreenSharingStarted();
    }
  }

  stopScreenSharingMode() {
    if (this.isScreenBeingShared) {
      this.isScreenBeingShared = false;
      this.handleScreenSharingStopped();
    }
  }

  handleScreenSharingStarted() {
    logger.info('Screen sharing mode enabled - hiding windows');

    // Never restore the diagram overlay automatically after a screen share.
    this._diagramShowSeq++;
    this.diagramVisible = false;
    this.unregisterDiagramShortcuts();
    
    this.windows.forEach((window, _type) => {
      if (!window.isDestroyed()) {
        window.hide();
        window.setPosition(-10000, -10000);
      }
    });
  }

  handleScreenSharingStopped() {
    logger.info('Screen sharing mode disabled - restoring windows');
    
    if (this.wasVisibleBeforeSharing) {
      this.moveWindowsToActiveScreen();
      this.showAllWindows();
    }
  }

  switchToWindow(windowType) {
    if (this.windows.has('chat') && this.windows.get('chat').isVisible()) {
      this.hideChatWindow();
      return;
    }

    if (!this.windowConfigs[windowType]) {
      logger.warn('Attempted to switch to unknown window type', { windowType });
      return;
    }

    if (this.isScreenBeingShared) {
      return;
    }

    const targetWindow = this.windows.get(windowType);
    if (targetWindow) {
      this.showOnCurrentDesktop(targetWindow);

      this.activeWindow = windowType;
      
      logger.info('Switched to window', {
        windowType,
        isVisible: this.isVisible
      });
    }
  }

  /** Settings and onboarding are opened on purpose and always allowed. */
  isTypingWindow(win) {
    return ['settings', 'onboarding'].some((type) => {
      const w = this.windows.get(type);
      return w && !w.isDestroyed() && win && w.id === win.id;
    });
  }

  showAllWindows() {
    if (this.isScreenBeingShared) {
      return;
    }
    this.userHidden = false;

    this.windows.forEach((window, type) => {
      // Only the overlay panels come back. Settings and onboarding are opened
      // on purpose (Cmd+,) and must never pop up when showing everything again;
      // the command bar stays hidden unless COMMAND_BAR=on.
      if (!SHOW_ALL_TYPES.has(type)) return;
      // The context panel only re-appears once it actually has content.
      if (type === 'llmResponse' && !this.llmHasContent) return;
      // The diagram overlay is independent of the main overlay's visibility;
      // only re-show it if the user had it open before hiding everything.
      if (type === 'diagram' && !this.diagramVisible) return;
      this.showOnCurrentDesktop(window);
    });
    
    this.isVisible = true;

    logger.info('All windows shown on current desktop', { 
      activeWindow: this.activeWindow,
      windowCount: this.windows.size 
    });
  }

  hideAllWindows() {
    this.userHidden = true;
    this.windows.forEach((window) => {
      if (!window.isDestroyed()) window.hide();
    });
    
    this.isVisible = false;
    this._diagramShowSeq++;
    this.diagramVisible = false;
    this.unregisterDiagramShortcuts();
    logger.info('All windows hidden');
  }

  toggleVisibility() {
    if (this.isScreenBeingShared) {
      return this.isVisible;
    }

    if (this.isVisible) {
      this.hideAllWindows();
    } else {
      this.showAllWindows();
    }
    
    return this.isVisible;
  }

  setInteractive(interactive) {
    this.isInteractive = interactive;
    
    this.windows.forEach((window, type) => {
      if (!window.isDestroyed()) {
        if (type === 'llmResponse' || type === 'chat' || type === 'main') {
          // Read-only overlays: always click-through, controlled by mouse gestures
          window.setIgnoreMouseEvents(true);
        } else if (type === 'diagram') {
          // Diagram panel always takes the mouse wheel (it is non-focusable,
          // so scrolling it never moves keyboard focus off your app)
          window.setIgnoreMouseEvents(false);
        } else if (interactive) {
          // Interactive mode: allow mouse events for all windows
          window.setIgnoreMouseEvents(false);
        } else {
          // Non-interactive mode: enable click-through with forwarding for all windows
          window.setIgnoreMouseEvents(true, { forward: true });
        }
        window.webContents.send('interaction-mode-changed', interactive);
      }
    });
    
    logger.info('Window interaction mode changed', { 
      interactive,
      clickThrough: !interactive,
      affectedWindows: Array.from(this.windows.keys())
    });
  }

  toggleInteraction() {
    this.setInteractive(!this.isInteractive);
    
    // Ensure all windows remain always-on-top after interaction mode change
    this.enforceAlwaysOnTopForAllWindows();
    
    return this.isInteractive;
  }

  // New method to enforce always-on-top for all windows
  enforceAlwaysOnTopForAllWindows() {
    this.windows.forEach((window, type) => {
      if (!window.isDestroyed()) {
        try {
          if (process.platform === 'darwin') {
            // Try multiple levels for macOS
            window.setAlwaysOnTop(true, 'pop-up-menu', 1);
            
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true, 'floating', 1);
              }
            }, 100);
            
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true, 'screen-saver', 1);
              }
            }, 200);
          } else {
            // Windows and Linux
            window.setAlwaysOnTop(true);
            
            // Additional enforcement after a short delay
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true);
              }
            }, 100);
          }
        } catch (error) {
          logger.warn('Error enforcing always-on-top', { 
            type, 
            error: error.message 
          });
          // Fallback to basic always-on-top
          try {
            window.setAlwaysOnTop(true);
          } catch (fallbackError) {
            logger.error('Fallback always-on-top failed', { 
              type, 
              error: fallbackError.message 
            });
          }
        }
      }
    });
    
    logger.debug('Enforced always-on-top for all windows with aggressive strategy', {
      platform: process.platform,
      windowCount: this.windows.size
    });
  }

  // Public method to manually enforce always-on-top for all windows
  forceAlwaysOnTopForAllWindows() {
    this.enforceAlwaysOnTopForAllWindows();
    logger.info('Manually enforced always-on-top for all windows');
  }

  // Debug method to test and verify always-on-top functionality
  testAlwaysOnTopForAllWindows() {
    const results = {};
    
    this.windows.forEach((window, type) => {
      if (!window.isDestroyed()) {
        try {
          const isAlwaysOnTop = window.isAlwaysOnTop();
          
          if (process.platform === 'darwin') {
            // Test different levels on macOS
            window.setAlwaysOnTop(true, 'screen-saver', 2);
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true, 'pop-up-menu', 2);
                setTimeout(() => {
                  if (!window.isDestroyed()) {
                    window.setAlwaysOnTop(true, 'floating', 2);
                  }
                }, 50);
              }
            }, 50);
          } else {
            // For other platforms
            window.setAlwaysOnTop(true);
            setTimeout(() => {
              if (!window.isDestroyed()) {
                window.setAlwaysOnTop(true);
              }
            }, 50);
          }
          
          results[type] = {
            success: true,
            isAlwaysOnTop: isAlwaysOnTop,
            isVisible: window.isVisible(),
            isDestroyed: window.isDestroyed()
          };
          
        } catch (error) {
          results[type] = {
            success: false,
            error: error.message,
            isDestroyed: window.isDestroyed()
          };
        }
      } else {
        results[type] = {
          success: false,
          error: 'Window is destroyed'
        };
      }
    });
    
    logger.info('Always-on-top test results', { 
      platform: process.platform,
      results 
    });
    
    return results;
  }

  showLLMResponse(content, metadata = {}) {
    logger.debug('showLLMResponse called', {
      isScreenBeingShared: this.isScreenBeingShared,
      contentLength: content.length,
      skill: metadata.skill
    });

    if (this.isScreenBeingShared) {
      logger.warn('LLM response blocked due to screen sharing mode');
      return;
    }

    const llmWindow = this.windows.get('llmResponse');
    if (!llmWindow) {
      logger.error('LLM response window not available');
      return;
    }

    // Ensure window is not destroyed before use
    if (llmWindow.isDestroyed()) {
      logger.error('LLM response window is destroyed');
      return;
    }

    logger.debug('Sending display-llm-response event to window');
    llmWindow.webContents.send('display-llm-response', {
      content,
      metadata,
      final: metadata && metadata.final !== false,
      timestamp: new Date().toISOString()
    });
    this.llmHasContent = true;
    this._streamTurnId = null;

    logger.debug('Showing LLM window without focus');
    this.showOnCurrentDesktop(llmWindow);

    // Re-assert the fixed layout whenever the context panel is shown.
    this.applyPanelLayout();
        
    logger.info('LLM response displayed', {
      contentLength: content.length,
      skill: metadata.skill,
      windowVisible: llmWindow.isVisible(),
      boundWindows: this.bindWindows
    });
  }

  showLLMLoading() {
    if (this.isScreenBeingShared) {
      logger.warn('LLM loading blocked due to screen sharing mode');
      return;
    }

    const llmWindow = this.windows.get('llmResponse');
    if (llmWindow) {
      logger.debug('Showing LLM loading state');
      llmWindow.webContents.send('show-loading');
      this.showOnCurrentDesktop(llmWindow);
      
      this.applyPanelLayout();
      logger.debug('LLM loading window shown');
    } else {
      logger.error('LLM window not available for loading state');
    }
  }

  hideLLMResponse() {
    const llmWindow = this.windows.get('llmResponse');
    if (llmWindow) {
      llmWindow.hide();
    }
  }

  /**
   * Forward a primary window delta to the context panel. The renderer shows
   * the streamed text progressively; the final markdown (including mermaid)
   * is rendered on window.done via showLLMResponse().
   */
  appendLLMResponse(delta, metadata = {}) {
    const llmWindow = this.windows.get('llmResponse');
    if (!llmWindow || llmWindow.isDestroyed() || this.isScreenBeingShared) return;
    try {
      // Reveal/dock only on the first delta of a turn. Streaming deltas then
      // just forward text; the renderer throttles its markdown re-renders.
      const isNewTurn = metadata.turnId !== this._streamTurnId;
      this._streamTurnId = metadata.turnId;
      llmWindow.webContents.send('window-delta', {
        delta: String(delta ?? ''),
        metadata,
        first: isNewTurn,
      });
      this.llmHasContent = true;
      if (isNewTurn || !llmWindow.isVisible()) this.showOnCurrentDesktop(llmWindow);
    } catch (error) {
      logger.warn('Failed to forward context panel delta', { error: error.message });
    }
  }

  /** Send the configured background alpha to one panel after it loads. */
  sendPanelOpacity(win) {
    if (!win || win.isDestroyed()) return;
    try {
      win.webContents.send('panel-opacity', { alpha: this.panelOpacity });
    } catch (error) {
      logger.warn('Failed to send panel opacity', { error: error.message });
    }
  }

  /** Update --panel-alpha in both panels at runtime (clamped to 0.1 - 1). */
  setPanelOpacity(value) {
    const parsed = parseFloat(value);
    if (Number.isFinite(parsed)) {
      this.panelOpacity = Math.max(0.1, Math.min(1, parsed));
    }
    ['llmResponse', 'chat'].forEach((type) => {
      this.sendPanelOpacity(this.windows.get(type));
    });
    return this.panelOpacity;
  }

  // Mouse gesture: show/hide the answer window without changing its content.
  toggleLLMResponse() {
    const llmWindow = this.windows.get('llmResponse');
    if (!llmWindow || llmWindow.isDestroyed()) return;
    if (llmWindow.isVisible()) {
      llmWindow.hide();
      logger.info('Answer window hidden by mouse');
    } else {
      if (this.isScreenBeingShared) return;
      this.applyPanelLayout();
      this.showOnCurrentDesktop(llmWindow);
      logger.info('Answer window shown by mouse');
    }
  }

  // Mouse gesture: scroll the answer window. screen x/y (optional) picks the
  // panel under the pointer; toBottom jumps to the newest answer.
  scrollLLMResponse({ dy = 0, x = null, y = null, toBottom = false } = {}) {
    const llmWindow = this.windows.get('llmResponse');
    if (!llmWindow || llmWindow.isDestroyed() || !llmWindow.isVisible()) return;
    let localX = null;
    let localY = null;
    if (Number.isFinite(x) && Number.isFinite(y)) {
      const b = llmWindow.getBounds();
      // uiohook reports physical pixels on Retina screens; convert to points.
      let scale = 1;
      try { scale = screen.getDisplayMatching(b).scaleFactor || 1; } catch (_) { /* ignore */ }
      const px = process.platform === 'darwin' ? x : x / scale;
      const py = process.platform === 'darwin' ? y : y / scale;
      localX = px - b.x;
      localY = py - b.y;
    }
    llmWindow.webContents.send('llm-scroll', { dy, x: localX, y: localY, toBottom: !!toBottom });
  }

  /**
   * Highlight one mermaid node in the context panel ('' clears the highlight).
   * The renderer only toggles a class: no re-render, layout, scroll or refit.
   */
  focusLLMNode(node) {
    const llmWindow = this.windows.get('llmResponse');
    if (!llmWindow || llmWindow.isDestroyed()) return;
    try {
      llmWindow.webContents.send('llm-focus', { node: String(node || '') });
    } catch (error) {
      logger.warn('Failed to send LLM focus', { error: error.message });
    }
  }

  /**
   * Show the read-only diagram overlay across the work area of the display
   * under the cursor. The renderer reloads the markdown from disk each time.
   * Never focuses the window: showInactive keeps the user's app focused.
   */
  async showDiagram() {
    if (this.isScreenBeingShared) {
      logger.warn('Diagram overlay blocked due to screen sharing mode');
      return;
    }

    // Any hide that lands while the window is being created invalidates this
    // show request via the sequence number below.
    const seq = ++this._diagramShowSeq;

    let diagramWindow;
    try {
      diagramWindow = await this.createDiagramWindow();
    } catch (error) {
      logger.error('Failed to create diagram window', { error: error.message });
      return;
    }
    if (seq !== this._diagramShowSeq) return;
    if (!diagramWindow || diagramWindow.isDestroyed()) {
      logger.error('Diagram window not available');
      return;
    }

    // Dock on the left, same panel as the AI answer window, so the code
    // editor on the right stays uncovered.
    const display = this.currentDisplay || screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
    const bounds = this.getLLMPanelBounds();

    try {
      diagramWindow.setBounds(bounds);
    } catch (error) {
      logger.warn('Failed to set diagram window bounds', { error: error.message });
    }

    // Ask the renderer to re-read the file before the window becomes visible.
    try {
      diagramWindow.webContents.send('diagram-reload');
    } catch (error) {
      logger.warn('Failed to request diagram reload', { error: error.message });
    }

    this.diagramVisible = true;
    try {
      diagramWindow.setIgnoreMouseEvents(false);
      diagramWindow.setOpacity(this.diagramOpacity);
    } catch (_) { /* ignore */ }
    // showOnCurrentDesktop applies the same always-on-top level used by the
    // LLM response window; showInactive never steals keyboard focus.
    try {
      this.showOnCurrentDesktop(diagramWindow);
    } catch (error) {
      logger.warn('Failed to apply diagram window visibility', { error: error.message });
    }
    try {
      if (this.userHidden) return;
      diagramWindow.showInactive();
    } catch (error) {
      logger.warn('Failed to show diagram window', { error: error.message });
      this.diagramVisible = false;
      return;
    }
    this.registerDiagramShortcuts();

    logger.info('Diagram overlay shown', {
      path: bounds,
      displayId: display.id
    });
  }

  hideDiagram() {
    // Invalidate any show that is still waiting for window creation.
    this._diagramShowSeq++;
    const diagramWindow = this.windows.get('diagram');
    if (diagramWindow && !diagramWindow.isDestroyed()) {
      diagramWindow.hide();
    }
    this.diagramVisible = false;
    this.unregisterDiagramShortcuts();
    logger.info('Diagram overlay hidden');
  }

  async toggleDiagram() {
    const diagramWindow = this.windows.get('diagram');
    const isVisible = this.diagramVisible ||
      (diagramWindow && !diagramWindow.isDestroyed() && diagramWindow.isVisible());

    if (isVisible) {
      this.hideDiagram();
      return;
    }

    // If a show is still in flight (window being created), treat the second
    // press as "hide": cancel the pending show, wait for it to settle, then
    // make sure the window really is hidden.
    if (this._diagramShowPromise) {
      this._diagramShowSeq++;
      try { await this._diagramShowPromise; } catch (_) { /* ignore */ }
      this.hideDiagram();
      return;
    }

    this._diagramShowPromise = this.showDiagram();
    try {
      await this._diagramShowPromise;
    } finally {
      this._diagramShowPromise = null;
    }
  }

  /**
   * Zoom/scroll shortcuts only exist while the diagram is visible so they do
   * not shadow other app shortcuts the rest of the time.
   */
  registerDiagramShortcuts() {
    if (this._diagramShortcutAccels.length > 0) return;

    const zoom = (action) => () => {
      const win = this.windows.get('diagram');
      if (win && !win.isDestroyed()) {
        win.webContents.send('diagram-zoom', { action });
      }
    };
    const scroll = (dx, dy) => () => {
      const win = this.windows.get('diagram');
      if (win && !win.isDestroyed()) {
        win.webContents.send('diagram-scroll', { dx, dy });
      }
    };
    const register = (accelerator, handler) => {
      try {
        // Already owned by another shortcut: don't track it, otherwise
        // unregisterDiagramShortcuts() would remove someone else's binding.
        if (globalShortcut.isRegistered(accelerator)) {
          logger.warn('Diagram shortcut already registered', { accelerator });
          return false;
        }
        const ok = globalShortcut.register(accelerator, handler);
        if (ok) {
          this._diagramShortcutAccels.push(accelerator);
        } else {
          logger.warn('Failed to register diagram shortcut', { accelerator });
        }
        return ok;
      } catch (error) {
        logger.warn('Failed to register diagram shortcut', {
          accelerator,
          error: error.message
        });
        return false;
      }
    };

    // On many layouts Cmd/Ctrl+Shift+= arrives as the Plus key. Register the
    // literal requested accelerator first and fall back to Plus if needed.
    if (!register('CommandOrControl+Shift+=', zoom('in'))) {
      register('CommandOrControl+Shift+Plus', zoom('in'));
    }
    register('CommandOrControl+Shift+-', zoom('out'));
    register('CommandOrControl+Shift+0', zoom('fit'));
    register('CommandOrControl+Shift+Up', scroll(0, -0.6));
    register('CommandOrControl+Shift+Down', scroll(0, 0.6));
    register('CommandOrControl+Shift+Left', scroll(-0.6, 0));
    register('CommandOrControl+Shift+Right', scroll(0.6, 0));
    const opacity = (delta) => () => {
      this.diagramOpacity = Math.max(0.2, Math.min(1, Math.round((this.diagramOpacity + delta) * 100) / 100));
      const win = this.windows.get('diagram');
      if (win && !win.isDestroyed()) win.setOpacity(this.diagramOpacity);
      logger.info('Diagram opacity changed', { opacity: this.diagramOpacity });
    };
    register('CommandOrControl+Shift+[', opacity(-0.1));
    register('CommandOrControl+Shift+]', opacity(0.1));

    logger.debug('Diagram shortcuts registered', {
      accelerators: this._diagramShortcutAccels
    });
  }

  unregisterDiagramShortcuts() {
    if (this._diagramShortcutAccels.length === 0) return;

    for (const accelerator of this._diagramShortcutAccels) {
      try {
        if (globalShortcut.isRegistered(accelerator)) {
          globalShortcut.unregister(accelerator);
        }
      } catch (error) {
        logger.debug('Failed to unregister diagram shortcut', {
          accelerator,
          error: error.message
        });
      }
    }
    this._diagramShortcutAccels = [];
    logger.debug('Diagram shortcuts unregistered');
  }

  showSettings() {
    if (this.isScreenBeingShared) return;

    const settingsWindow = this.windows.get('settings');
    if (settingsWindow) {
      this.showOnCurrentDesktop(settingsWindow);
      this.centerWindow(settingsWindow); // This now positions at top-center
      
      // Notify that settings window is shown
      setTimeout(() => {
        settingsWindow.webContents.send('settings-window-shown');
      }, 50);
      
      logger.info('Settings window displayed at top');
    }
  }

  hideSettings() {
    const settingsWindow = this.windows.get('settings');
    if (settingsWindow) {
      settingsWindow.hide();
    }
  }

  async showOnboarding() {
    if (this.isScreenBeingShared) return null;

    let onboardingWindow = this.windows.get('onboarding');
    if (!onboardingWindow) {
      onboardingWindow = await this.createWindow('onboarding');
      this.windows.set('onboarding', onboardingWindow);

      // Once the wizard renderer signals it's ready, send it the
      // current first-run status so it can pre-populate correctly.
      onboardingWindow.webContents.once('did-finish-load', () => {
        logger.info('Onboarding window loaded');
      });
    }

    this.showOnCurrentDesktop(onboardingWindow);
    this.centerWindow(onboardingWindow);
    // never focus: Fox AI windows are non-focusable
    logger.info('Onboarding window displayed');
    return onboardingWindow;
  }

  hideOnboarding() {
    const onboardingWindow = this.windows.get('onboarding');
    if (onboardingWindow) {
      onboardingWindow.hide();
    }
  }

  closeOnboarding() {
    const onboardingWindow = this.windows.get('onboarding');
    if (onboardingWindow && !onboardingWindow.isDestroyed()) {
      onboardingWindow.close();
    }
    this.windows.delete('onboarding');
  }

  /**
   * Left context panel bounds (also used by the diagram overlay). Derived
   * from the work area only — the hidden main window is never consulted.
   */
  getLLMPanelBounds() {
    return this.roundBounds(this.getPanelLayout().context);
  }

  applyLLMPanelBounds() {
    return this.applyPanelLayout();
  }

  expandLLMWindow(contentMetrics = null) {
    contentSizing.expandContentWindow(this, contentMetrics);
  }

  calculateOptimalWindowSize(contentMetrics) {
    const display = this.currentDisplay || screen.getPrimaryDisplay();
    const workArea = display.workArea || display.workAreaSize;
    return contentSizing.computeOptimalSize(workArea, contentMetrics);
  }

  centerWindow(window) {
    const display = this.currentDisplay || screen.getPrimaryDisplay();
    const { x: displayX, y: displayY, width: screenWidth } = display.workArea || display.workAreaSize;
    const [windowWidth] = window.getSize();
    
    // Center horizontally but position at top
    const topMargin = 20;
    const x = displayX + Math.round((screenWidth - windowWidth) / 2);
    const y = displayY + topMargin;
    
    window.setPosition(x, y);
    
    logger.debug('Positioned window at top-center', {
      position: `${x},${y}`,
      topMargin,
      display: display.id || 'primary'
    });
  }

  broadcastToAllWindows(channel, data) {
    broadcast.broadcastToAllWindows(this.windows, channel, data);
  }

  getWindow(type) {
    return this.windows.get(type);
  }

  getActiveWindow() {
    return this.windows.get(this.activeWindow);
  }

  getWindowStats() {
    const stats = {};
    
    this.windows.forEach((window, type) => {
      stats[type] = {
        isVisible: window.isVisible(),
        isFocused: window.isFocused(),
        position: window.getPosition(),
        size: window.getSize()
      };
    });
    
    return {
      windows: stats,
      activeWindow: this.activeWindow,
      isInteractive: this.isInteractive,
      isVisible: this.isVisible,
      isScreenBeingShared: this.isScreenBeingShared,
      screenCaptureStatus: { ...this.screenCaptureStatus }
    };
  }

  destroyAllWindows() {
    this.unregisterDiagramShortcuts();
    this._diagramShowSeq++;
    this.diagramVisible = false;
    this.llmHasContent = false;

    this.windows.forEach((window, type) => {
      logger.debug('Destroying window', { type });
      if (!window.isDestroyed()) {
        window.destroy();
      }
    });
    
    this.windows.clear();
    
    // Clean up all watchers
    if (this.screenWatcher) {
      clearInterval(this.screenWatcher);
      this.screenWatcher = null;
    }
    
    if (this.desktopWatcher) {
      clearInterval(this.desktopWatcher);
      this.desktopWatcher = null;
    }

    if (this.screenCaptureAvailabilityWatcher) {
      clearInterval(this.screenCaptureAvailabilityWatcher);
      this.screenCaptureAvailabilityWatcher = null;
    }
    
    logger.info('All windows destroyed');
  }

  setupScreenTracking() {
    // Initialize with current cursor position to get the active display
    const cursorPoint = screen.getCursorScreenPoint();
    this.currentDisplay = screen.getDisplayNearestPoint(cursorPoint);
    
    screen.on('display-added', () => {
      logger.debug('Display added');
      this.handleDisplayChange();
    });

    screen.on('display-removed', () => {
      logger.debug('Display removed');
      this.handleDisplayChange();
    });

    screen.on('display-metrics-changed', () => {
      logger.debug('Display metrics changed');
      this.handleDisplayChange();
    });

    // More frequent tracking during initialization
    this.screenWatcher = setInterval(() => {
      this.trackActiveScreen();
    }, 2000);

    // SIMPLIFIED desktop tracking
    this.setupDesktopTracking();

    logger.info('Screen and desktop tracking initialized', {
      currentDisplay: this.currentDisplay.id,
      cursorPosition: cursorPoint
    });
  }

  handleDisplayChange() {
    setTimeout(() => {
      // Re-read the display: its work area may have changed without its id.
      this.currentDisplay = screen.getDisplayNearestPoint(screen.getCursorScreenPoint());
      this.applyPanelLayout();
      this.moveWindowsToActiveScreen();
    }, 500);
  }

  trackActiveScreen() {
    if (this.isScreenBeingShared) return;

    const cursorPoint = screen.getCursorScreenPoint();
    const activeDisplay = screen.getDisplayNearestPoint(cursorPoint);
    
    if (!this.currentDisplay || activeDisplay.id !== this.currentDisplay.id) {
      this.currentDisplay = activeDisplay;
      this.moveWindowsToActiveScreen();
      
      logger.debug('Active screen changed', {
        displayId: activeDisplay.id,
        bounds: activeDisplay.bounds
      });
    }
  }

  moveWindowsToActiveScreen() {
    if (!this.currentDisplay || this.isScreenBeingShared) return;

    const { x: displayX, y: displayY, width: displayWidth } = this.currentDisplay.workArea;

    // The two panels are the primary overlay: always re-layout them on the
    // newly active display, whether or not legacy window binding is enabled.
    this.applyPanelLayout();

    this.windows.forEach((window, type) => {
      if (!window || window.isDestroyed()) return;
      // Panels were just positioned above.
      if (type === 'llmResponse' || type === 'chat') {
        if (window.isVisible()) this.showOnCurrentDesktop(window);
        return;
      }

      const [windowWidth] = window.getSize();
      const topMargin = 20;
      let newX = displayX + 100;
      let newY = displayY + topMargin;

      switch (type) {
        case 'main':
        case 'skills':
          newX = displayX + 50;
          newY = displayY + topMargin + (type === 'skills' ? 100 : 0);
          break;
        case 'settings':
          newX = displayX + (displayWidth - windowWidth) / 2;
          break;
        case 'diagram': {
          const b = this.getLLMPanelBounds();
          window.setBounds(b);
          newX = b.x;
          newY = b.y;
          break;
        }
        default:
          break;
      }

      window.setPosition(Math.round(newX), Math.round(newY));

      if (process.platform === 'darwin') {
        window.setAlwaysOnTop(true, 'screen-saver', 1);
      } else {
        window.setAlwaysOnTop(true);
      }

      if (window.isVisible()) this.showOnCurrentDesktop(window);

      logger.debug('Window moved to active screen and shown on current desktop', {
        type,
        position: `${newX},${newY}`,
        isVisible: window.isVisible(),
        displayId: this.currentDisplay.id
      });
    });
  }

  setupDesktopTracking() {
    // MUCH less aggressive desktop tracking
    this.desktopWatcher = setInterval(() => {
      this.trackDesktopChanges();
    }, 10000); // Changed from 1500ms to 10000ms (10 seconds)

    logger.info('Desktop tracking initialized');
  }

  trackDesktopChanges() {
    if (this.isScreenBeingShared) return;

    // Simplified tracking - just log changes
    if (process.platform === 'darwin') {
      const cursorPoint = screen.getCursorScreenPoint();
      const currentSpaceSignature = `${cursorPoint.x}_${cursorPoint.y}`;
      
      if (this.lastActiveSpace && this.lastActiveSpace !== currentSpaceSignature) {
        logger.debug('Desktop space might have changed');
      }
      
      this.lastActiveSpace = currentSpaceSignature;
    }
  }

  // REMOVED all the aggressive enforcement methods that were causing flickering:
  // - handlePossibleSpaceChange()
  // - handleSpaceChange() 
  // - ensureWindowVisibility()
  // - enforceWindowProperties()
  // - enforceAllWindowProperties()
  // - enforceAlwaysOnTop()

  // Public methods for manual screen sharing control
  enableScreenSharingMode() {
    this.startScreenSharingMode();
  }

  disableScreenSharingMode() {
    this.stopScreenSharingMode();
  }

  isInScreenSharingMode() {
    return this.isScreenBeingShared;
  }

  // Window binding management methods
  setWindowBinding(enabled) {
    return windowBinding.setWindowBinding(this, enabled);
  }

  toggleWindowBinding() {
    return windowBinding.toggleWindowBinding(this);
  }

  getWindowBindingStatus() {
    return windowBinding.getWindowBindingStatus(this);
  }

  setWindowGap(gap) {
    return windowBinding.setWindowGap(this, gap);
  }

  showChatWindow() {
    const chatWindow = this.windows.get('chat');
    if (chatWindow && !chatWindow.isDestroyed()) {
      this.showOnCurrentDesktop(chatWindow);
      logger.debug('Chat window shown');
    }
  }

  hideChatWindow() {
    const chatWindow = this.windows.get('chat');
    if (chatWindow && !chatWindow.isDestroyed()) {
      chatWindow.hide();
      logger.debug('Chat window hidden');
    }
  }

  handleRecordingStarted(details = {}) {
    this.isRecording = true;
    this.showChatWindow();
    // Notify all windows about recording state. `source: 'system-audio'`
    // means the Python backend captures audio, so no window opens the mic.
    this.broadcastToAllWindows('recording-started', details);
    logger.debug('Recording started, chat window shown');
  }

  handleRecordingStopped() {
    this.isRecording = false;
    // Notify all windows about recording state
    this.broadcastToAllWindows('recording-stopped');
    logger.debug('Recording stopped, chat window kept visible for the response');
  }

  broadcastSkillChange(skill) {
    broadcast.broadcastSkillChange(this.windows, skill);
  }
}

module.exports = new WindowManager();
