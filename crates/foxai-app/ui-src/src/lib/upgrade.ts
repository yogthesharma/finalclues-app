/**
 * Upgrade prompts (C11 §9.2).
 *
 * Two surfaces can ask for more credits: the overlay card shown when the
 * balance is gone (`credits_card`) and the "Buy credits" action in the expanded
 * home / settings (`settings`). `upgrade_prompt_shown` is sent once per surface
 * per app run — the Rust side dedupes again across every window — and
 * `upgrade_clicked` on every click. The event names and the enum values are
 * kept here so the UI cannot drift from the catalog (values outside the enum
 * are dropped in Rust).
 */
import type { CardKind } from "./types";

/** A place the app asks for credits. Matches the Rust catalog enum. */
export type UpgradeSurface = "credits_card" | "settings";

/** What happened to the prompt. */
export type UpgradeAction = "shown" | "clicked";

/** The catalog event for each action. */
export const UPGRADE_EVENTS: Record<UpgradeAction, string> = {
  shown: "upgrade_prompt_shown",
  clicked: "upgrade_clicked",
};

/** The `track` command's sender, injectable so the helper is unit testable. */
export type SendEvent = (
  event: string,
  props?: Record<string, unknown>,
) => void;

/** The property bag for `surface`: the only property these events carry. */
export function upgradeProps(surface: UpgradeSurface): {
  surface: UpgradeSurface;
} {
  return { surface };
}

/** The card kinds that are the out-of-credits prompt. */
const CARD_SURFACES: Partial<Record<CardKind, UpgradeSurface>> = {
  "out-of-credits": "credits_card",
};

/** The upgrade surface a card shows, or `null` for every other card. */
export function cardUpgradeSurface(kind: CardKind): UpgradeSurface | null {
  return CARD_SURFACES[kind] ?? null;
}

/** Surfaces already reported this run (the UI-side half of the dedupe). */
const shownThisRun = new Set<UpgradeSurface>();

/**
 * Report that the prompt for `surface` is now visible.
 *
 * A second call for the same surface in the same app run is a no-op, so
 * remounting the card does not even reach the Rust side.
 */
export function trackUpgradeShown(surface: UpgradeSurface, send: SendEvent): void {
  if (shownThisRun.has(surface)) return;
  shownThisRun.add(surface);
  send(UPGRADE_EVENTS.shown, upgradeProps(surface));
}

/** Report one click on the prompt for `surface`; every click counts. */
export function trackUpgradeClicked(
  surface: UpgradeSurface,
  send: SendEvent,
): void {
  send(UPGRADE_EVENTS.clicked, upgradeProps(surface));
}

/** Forget what was reported this run (tests only). */
export function resetUpgradeShown(): void {
  shownThisRun.clear();
}
