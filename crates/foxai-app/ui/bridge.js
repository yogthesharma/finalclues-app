// Tauri bridge shared by the overlay and settings pages.
//
// `withGlobalTauri` (tauri.conf.json) exposes `window.__TAURI__`; this file
// wraps the two calls the pages need — `invoke` for commands and `listen` for
// events — and a clipboard helper, so no page depends on Tauri's global shape.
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

  // Subscribe to a Tauri event; the listener is kept for the page's lifetime.
  function listen(name, cb) {
    if (typeof event.listen !== "function") {
      return Promise.resolve(function () {});
    }
    return event.listen(name, function (tauriEvent) {
      try {
        cb(tauriEvent && tauriEvent.payload);
      } catch (err) {
        console.error("[" + name + "] handler failed", err);
      }
    });
  }

  function copyToClipboard(text) {
    const value = String(text == null ? "" : text);
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard
        .writeText(value)
        .then(function () { return true; })
        .catch(function () { return fallbackCopy(value); });
    }
    return Promise.resolve(fallbackCopy(value));
  }

  function fallbackCopy(value) {
    try {
      const area = document.createElement("textarea");
      area.value = value;
      area.setAttribute("readonly", "");
      area.style.position = "fixed";
      area.style.opacity = "0";
      document.body.appendChild(area);
      area.select();
      const ok = document.execCommand("copy");
      area.remove();
      return ok;
    } catch (_) {
      return false;
    }
  }

  window.fclues = {
    invoke: invoke,
    listen: listen,
    copyToClipboard: copyToClipboard,
  };
})();
