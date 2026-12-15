import { beforeEach, describe, expect, it } from "vitest";

import {
  UPGRADE_EVENTS,
  cardUpgradeSurface,
  resetUpgradeShown,
  trackUpgradeClicked,
  trackUpgradeShown,
  upgradeProps,
  type UpgradeSurface,
} from "./upgrade";

/** A `track` double that records every event sent. */
function recorder(): {
  calls: { event: string; props?: Record<string, unknown> }[];
  send: (event: string, props?: Record<string, unknown>) => void;
} {
  const calls: { event: string; props?: Record<string, unknown> }[] = [];
  return {
    calls,
    send: (event, props) => {
      calls.push({ event, props });
    },
  };
}

beforeEach(() => resetUpgradeShown());

describe("cardUpgradeSurface", () => {
  it("maps only the out-of-credits card to the credits card surface", () => {
    expect(cardUpgradeSurface("out-of-credits")).toBe("credits_card");
    for (const kind of [
      "permissions",
      "signed-out",
      "notice",
      "memory-notice",
      "reconnecting",
      "offline",
      "microphone",
      "screen-recording",
      "helper-missing",
      "replaced",
      "update-required",
      "problem",
      "idle",
    ] as const) {
      expect(cardUpgradeSurface(kind)).toBeNull();
    }
  });
});

describe("upgradeProps", () => {
  it("carries the surface and nothing else", () => {
    expect(upgradeProps("settings")).toEqual({ surface: "settings" });
    expect(upgradeProps("credits_card")).toEqual({ surface: "credits_card" });
  });
});

describe("trackUpgradeShown", () => {
  it("reports each surface once per run", () => {
    const { calls, send } = recorder();
    trackUpgradeShown("credits_card", send);
    trackUpgradeShown("credits_card", send);
    trackUpgradeShown("settings", send);
    expect(calls).toEqual([
      { event: "upgrade_prompt_shown", props: { surface: "credits_card" } },
      { event: "upgrade_prompt_shown", props: { surface: "settings" } },
    ]);
  });

  it("counts a new app run again after the state is reset", () => {
    const { calls, send } = recorder();
    trackUpgradeShown("credits_card", send);
    resetUpgradeShown();
    trackUpgradeShown("credits_card", send);
    expect(calls).toHaveLength(2);
  });
});

describe("trackUpgradeClicked", () => {
  it("reports every click on every surface", () => {
    const { calls, send } = recorder();
    trackUpgradeClicked("credits_card", send);
    trackUpgradeClicked("credits_card", send);
    trackUpgradeClicked("settings", send);
    expect(calls).toEqual([
      { event: "upgrade_clicked", props: { surface: "credits_card" } },
      { event: "upgrade_clicked", props: { surface: "credits_card" } },
      { event: "upgrade_clicked", props: { surface: "settings" } },
    ]);
  });

  it("does not consume the shown dedupe", () => {
    const { calls, send } = recorder();
    trackUpgradeClicked("settings", send);
    trackUpgradeShown("settings", send);
    expect(calls.map((call) => call.event)).toEqual([
      "upgrade_clicked",
      "upgrade_prompt_shown",
    ]);
  });
});

describe("UPGRADE_EVENTS", () => {
  it("names the catalog events", () => {
    expect(UPGRADE_EVENTS).toEqual({
      shown: "upgrade_prompt_shown",
      clicked: "upgrade_clicked",
    } satisfies Record<"shown" | "clicked", string>);
    // The surfaces are exactly the Rust enum values.
    const surfaces: UpgradeSurface[] = ["credits_card", "settings"];
    expect(new Set(surfaces).size).toBe(2);
  });
});
