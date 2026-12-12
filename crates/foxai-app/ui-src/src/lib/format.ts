/**
 * Small formatters shared by the routes, ported from `overlay.js`.
 */

import type { AccountStatus, ModeRates } from "./types";

/** A meeting timestamp as "Dec 9, 2026, 14:05", or "" when unusable. */
export function formatDate(ms: unknown): string {
  if (!ms) return "";
  const date = new Date(Number(ms));
  if (Number.isNaN(date.getTime())) return "";
  try {
    return date.toLocaleString(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return date.toISOString().slice(0, 16).replace("T", " ");
  }
}

/** A short date for the plan reset ("Jan 1, 2027"), or "" when unusable. */
export function formatShortDate(value: unknown): string {
  const text = String(value ?? "").trim();
  if (!text) return "";
  const date = new Date(text);
  if (Number.isNaN(date.getTime())) return text;
  try {
    return date.toLocaleDateString(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    });
  } catch {
    return text;
  }
}

/** Integer credits per minute -> "8 credits/min"; never a guessed value. */
export function creditsRateLabel(credits: unknown): string {
  const value = Number(credits);
  if (!Number.isFinite(value) || value <= 0) return "";
  return `${value} credits/min`;
}

/** Integer cents per minute -> "$0.08/min"; never a guessed value. */
export function rateLabel(cents: unknown): string {
  const value = Number(cents);
  if (!Number.isFinite(value) || value <= 0) return "";
  return `$${(value / 100).toFixed(2)}/min`;
}

/** `-1` is the unlimited marker; a missing value shows nothing. */
export function minutesLeftLabel(minutes: unknown): string {
  if (minutes === null || minutes === undefined) return "";
  const value = Number(minutes);
  if (!Number.isFinite(value)) return "";
  if (value < 0) return "unlimited";
  return `${value} min left`;
}

/** A credit count with thousands separators. */
export function formatCredits(credits: unknown): string {
  const value = Math.max(0, Math.trunc(Number(credits) || 0));
  return value.toLocaleString("en-US");
}

/** A one-line credits/plan summary, or "" when nothing is known yet. */
export function creditsSummary(
  account: AccountStatus | null,
  credits: ModeRates | null,
): string {
  if (credits?.creditsUnlimited) return "Unlimited credits";
  if (credits && credits.creditsTotal !== undefined) {
    const plan = credits.planName ? `${credits.planName} plan · ` : "";
    return `${plan}${formatCredits(credits.creditsTotal)} credits`;
  }
  if (account?.plan) {
    return `${account.plan} plan${account.balance ? ` · ${account.balance}` : ""}`;
  }
  return account?.balance || "";
}

/** The tab name for an answer view (`workflow` → design, `project` → code). */
export function tabFromView(view: unknown): "design" | "code" | "notes" {
  const name = String(view ?? "").toLowerCase();
  if (name === "workflow") return "design";
  if (name === "code" || name === "project") return "code";
  return "notes";
}

// The meeting name is the user's title when it is meaningful, otherwise the
// latest AI topic. Default titles are never shown.
const PLACEHOLDER_TITLE = /^(?:meeting|new meeting|meeting\s+\d{4}-\d{2}-\d{2})$/i;
// A title generated from a detected call ("Zoom call") yields to the AI topic.
const CALL_TITLE =
  /^(?:zoom|microsoft teams|teams|webex|facetime|slack huddle|google meet) call$/i;

export function isPlaceholderTitle(title: unknown): boolean {
  const value = String(title ?? "").trim();
  return PLACEHOLDER_TITLE.test(value) || CALL_TITLE.test(value);
}
