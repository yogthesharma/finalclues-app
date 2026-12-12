import { createStore, useStore } from "./store";

/**
 * The signed-in shell's own navigation, separate from the Rust route
 * (`home` / `meeting` / `settings`). The overlay has one window and three
 * routes; everything the user browses when not in a meeting — Home, Series and
 * Meetings — lives under the single `home` route, so this tiny store remembers
 * which of those pages is showing (and which Series is drilled open).
 *
 * Settings stays a real route (`settings`), because the CLI, the tray and the
 * `reveal-section` events navigate to it by name; the shell derives the
 * Settings page from `route === "settings"` instead of duplicating it here.
 */
export type ShellPage = "home" | "series" | "meetings";

export interface NavState {
  page: ShellPage;
  /** The Series whose meetings are drilled open, or `null` for the list. */
  seriesId: string | null;
}

export const navStore = createStore<NavState>({ page: "home", seriesId: null });

export function useNav<S>(selector: (state: NavState) => S): S {
  return useStore(navStore, selector);
}

/** Select a top-level page, clearing any drilled-in Series. */
export function setPage(page: ShellPage): void {
  navStore.set(() => ({ page, seriesId: null }));
}

/** Show the Series page, optionally drilled into one Series' meetings. */
export function openSeries(seriesId: string | null): void {
  navStore.set(() => ({ page: "series", seriesId }));
}
