// Tauri bridge for the ported Electron pages.
//
// Keeps the `window.electronAPI` / `window.api` surface the legacy renderer
// code calls, but backs it with Tauri's `window.__TAURI__` global (enabled with
// `withGlobalTauri` in tauri.conf.json): `core.invoke` for commands and
// `event.listen` for events. Because the same method names are provided, the
// ported page scripts change as little as possible.
(function () {
  "use strict";

  const tauri = window.__TAURI__ || {};
  const core = tauri.core || {};
  const event = tauri.event || {};

  function invoke(command, args) {
    if (typeof core.invoke !== "function") {
      return Promise.reject(new Error("Tauri invoke is unavailable"));
    }
    return core.invoke(command, args);
  }

  // Listen to a Tauri event and call cb(event, payload), matching the
  // ipcRenderer.on(name, (event, ...args)) shape the page code expects.
  function on(name, cb) {
    if (typeof event.listen !== "function") {
      return Promise.resolve(function () {});
    }
    return event.listen(name, function (tauriEvent) {
      try {
        cb(tauriEvent, tauriEvent.payload);
      } catch (err) {
        console.error("[" + name + "] handler failed", err);
      }
    });
  }

  function onSimple(name, cb) {
    return on(name, function () {
      try {
        cb();
      } catch (err) {
        console.error("[" + name + "] handler failed", err);
      }
    });
  }

  window.electronAPI = {
    // Clipboard + window helpers used by the shared dom helpers.
    copyToClipboard: function (text) {
      const value = String(text == null ? "" : text);
      if (navigator.clipboard && navigator.clipboard.writeText) {
        return navigator.clipboard
          .writeText(value)
          .then(function () { return true; })
          .catch(function () { return false; });
      }
      return Promise.resolve(false);
    },
    closeWindow: function () {
      return invoke("close_window");
    },
    // The signed-out overlay banner opens the settings Account section (C8 §6).
    openAccountSettings: function () {
      return invoke("open_settings_account");
    },
    expandLlmWindow: function (contentMetrics) {
      return invoke("resize_llm_window_for_content", {
        contentMetrics: contentMetrics || {},
      });
    },
    resizeLlmWindowForContent: function (contentMetrics) {
      return invoke("resize_llm_window_for_content", {
        contentMetrics: contentMetrics || {},
      });
    },

    // Diagram window.
    getDiagram: function () {
      return invoke("get_diagram");
    },
    onDiagramReload: function (cb) {
      return on("diagram-reload", function () { cb(); });
    },
    onDiagramZoom: function (cb) {
      return on("diagram-zoom", cb);
    },
    onDiagramScroll: function (cb) {
      return on("diagram-scroll", cb);
    },

    // Answer overlay events, matching backend-bridge.js routing.
    onShowLoading: function (cb) {
      return onSimple("show-loading", cb);
    },
    onDisplayLlmResponse: function (cb) {
      return on("display-llm-response", cb);
    },
    onWindowDelta: function (cb) {
      return on("window-delta", cb);
    },
    onPanelOpacity: function (cb) {
      return on("panel-opacity", cb);
    },
    onLlmFocus: function (cb) {
      return on("llm-focus", cb);
    },
    onLlmScroll: function (cb) {
      return on("llm-scroll", cb);
    },
    onSessionCleared: function (cb) {
      return onSimple("session-cleared", cb);
    },
    onTranscriptionReceived: function (cb) {
      return on("transcription-received", cb);
    },
    onTranscriptPartial: function (cb) {
      return on("transcript-partial", cb);
    },
    onSpeechStatus: function (cb) {
      return on("speech-status", cb);
    },

    // Generic receive/remove, used by the page scripts directly.
    receive: function (name, cb) {
      return on(name, cb);
    },
    removeAllListeners: function () {
      // Tauri event listeners are unsubscribed by the handle returned from
      // listen(); the pages keep them for the page's lifetime.
    },
  };

  // The legacy `window.api` (settings window) surface.
  window.api = {
    send: function (channel, _data) {
      if (channel === "quit-app") {
        window.electronAPI.closeWindow();
      }
    },
    receive: function (name, cb) {
      return on(name, function (_event, payload) { cb(payload); });
    },
  };
})();
