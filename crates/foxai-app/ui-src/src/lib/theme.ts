import { useSyncExternalStore } from "react";

import { invoke } from "./bridge";

/**
 * The app theme, shared by the settings Appearance control and the root.
 *
 * The choice is `light` (the default), `dark` or `system`. It is persisted in
 * the existing settings/config path (`ui.theme` in `config.toml`, written by
 * `config_set`) and cached in `localStorage` so `overlay.html`'s inline script
 * can apply it before the first paint. The `dark` class on `<html>` is what
 * every semantic colour token keys off.
 */
export type ThemeChoice = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

const STORAGE_KEY = "fclues-theme";

function readCached(): ThemeChoice {
  try {
    const value = window.localStorage.getItem(STORAGE_KEY);
    if (value === "light" || value === "dark" || value === "system") {
      return value;
    }
  } catch {
    /* storage unavailable */
  }
  return "light";
}

export function resolveTheme(choice: ThemeChoice): ResolvedTheme {
  if (choice === "dark") return "dark";
  if (choice === "light") return "light";
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

/** Apply a choice to `<html>` and return the theme that results. */
export function applyTheme(choice: ThemeChoice): ResolvedTheme {
  const resolved = resolveTheme(choice);
  document.documentElement.classList.toggle("dark", resolved === "dark");
  document.documentElement.style.colorScheme = resolved;
  return resolved;
}

let current: ThemeChoice | null = null;
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

export function getThemeChoice(): ThemeChoice {
  current ??= readCached();
  return current;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The current choice, re-rendering the caller when it changes. */
export function useThemeChoice(): ThemeChoice {
  return useSyncExternalStore(subscribe, getThemeChoice, () => "light");
}

/**
 * Choose a theme: apply it, cache it for the next paint, and persist it to the
 * config file. The write is best-effort (the UI still switches when it fails).
 */
export function setThemeChoice(choice: ThemeChoice): void {
  current = choice;
  applyTheme(choice);
  try {
    window.localStorage.setItem(STORAGE_KEY, choice);
  } catch {
    /* storage unavailable */
  }
  emit();
  void invoke("config_set", { key: "ui.theme", value: choice }).catch((error) => {
    console.warn("[theme] could not save the theme", error);
  });
}

/**
 * Read `ui.theme` from the config file and apply it. Called once on startup so
 * a theme chosen in a previous run is restored even if the localStorage cache
 * was cleared. Falls back to the cached choice on any failure.
 */
export async function loadThemeFromConfig(): Promise<void> {
  try {
    const entries = await invoke<{ key: string; value: string }[]>("config_list");
    const entry = entries.find((item) => item.key === "ui.theme");
    const value = entry?.value;
    if (value === "light" || value === "dark" || value === "system") {
      current = value;
      applyTheme(value);
      try {
        window.localStorage.setItem(STORAGE_KEY, value);
      } catch {
        /* storage unavailable */
      }
      emit();
      return;
    }
  } catch (error) {
    console.warn("[theme] could not load the theme", error);
  }
  applyTheme(getThemeChoice());
}

// Keep "system" in step with the OS while it is selected.
window
  .matchMedia("(prefers-color-scheme: dark)")
  .addEventListener("change", () => {
    if (getThemeChoice() === "system") applyTheme("system");
  });
