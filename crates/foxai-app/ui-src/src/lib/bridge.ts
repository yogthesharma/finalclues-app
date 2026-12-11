/**
 * The Tauri bridge, shared by every view.
 *
 * `withGlobalTauri` (tauri.conf.json) exposes `window.__TAURI__`; this module
 * wraps the two calls the pages need — `invoke` for commands and `listen` for
 * events — plus a clipboard helper, so no component depends on Tauri's global
 * shape. It is the direct port of the old `bridge.js`.
 */

interface TauriEvent<T> {
  payload: T;
}

interface TauriGlobal {
  core?: {
    invoke?: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  };
  event?: {
    listen?: <T>(
      name: string,
      handler: (event: TauriEvent<T>) => void,
    ) => Promise<() => void>;
  };
}

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
  }
}

function tauri(): TauriGlobal {
  return window.__TAURI__ ?? {};
}

/** Run a Tauri command. Rejects when the bridge is unavailable. */
export function invoke<T = unknown>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const core = tauri().core;
  if (typeof core?.invoke !== "function") {
    return Promise.reject(new Error("Tauri invoke is unavailable"));
  }
  return core.invoke<T>(command, args);
}

/**
 * Subscribe to a Tauri event; the listener is kept for the page's lifetime.
 * Returns an unsubscribe function (a no-op when the bridge is unavailable).
 */
export function listen<T = unknown>(
  name: string,
  callback: (payload: T) => void,
): Promise<() => void> {
  const event = tauri().event;
  if (typeof event?.listen !== "function") {
    return Promise.resolve(() => {});
  }
  return event.listen<T>(name, (tauriEvent) => {
    try {
      callback(tauriEvent?.payload);
    } catch (error) {
      console.error(`[${name}] handler failed`, error);
    }
  });
}

function fallbackCopy(value: string): boolean {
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
  } catch {
    return false;
  }
}

/** Copy text to the clipboard, falling back to `execCommand`. */
export function copyToClipboard(text: unknown): Promise<boolean> {
  const value = String(text ?? "");
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard
      .writeText(value)
      .then(() => true)
      .catch(() => fallbackCopy(value));
  }
  return Promise.resolve(fallbackCopy(value));
}

/** `invoke` that logs the command name when it fails, like the old overlay. */
export function invokeLogged<T = unknown>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(command, args).catch((error) => {
    console.warn(`[overlay] ${command} failed`, error);
    throw error;
  });
}
