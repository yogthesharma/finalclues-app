import { describe, expect, it } from "vitest";

import { crossfade, resizePlan, RESIZE_SECONDS } from "./fluid";

const HOME = { width: 460, height: 140 };
const MEETING = { width: 880, height: 600 };

describe("resizePlan", () => {
  it("grows the window to the target before the panel animates", () => {
    const plan = resizePlan(HOME, MEETING);
    expect(plan.changed).toBe(true);
    expect(plan.grow).toEqual(MEETING);
    expect(plan.target).toEqual(MEETING);
  });

  it("keeps the window large when the panel shrinks, and shrinks afterwards", () => {
    const plan = resizePlan(MEETING, HOME);
    expect(plan.changed).toBe(true);
    // The window must not follow the panel down; it shrinks once the animation ended.
    expect(plan.grow).toEqual(MEETING);
    expect(plan.target).toEqual(HOME);
  });

  it("grows one axis and shrinks the other in the right order", () => {
    const plan = resizePlan({ width: 880, height: 140 }, HOME);
    expect(plan.grow).toEqual({ width: 880, height: 140 });
    expect(plan.target).toEqual(HOME);
    expect(plan.changed).toBe(true);
  });

  it("reports no change when the sizes match", () => {
    const plan = resizePlan(HOME, { ...HOME });
    expect(plan.changed).toBe(false);
    expect(plan.grow).toEqual(HOME);
    expect(plan.target).toEqual(HOME);
  });

  it("never asks for a window smaller than either size", () => {
    const odd = { width: 400, height: 500 };
    const plan = resizePlan(odd, { width: 470, height: 360 });
    expect(plan.grow.width).toBe(470);
    expect(plan.grow.height).toBe(500);
    expect(plan.target).toEqual({ width: 470, height: 360 });
  });
});

describe("crossfade", () => {
  it("is instant when motion is reduced", () => {
    expect(crossfade(true).transition).toEqual({ duration: 0, ease: "easeOut" });
    expect(crossfade(false).transition.duration).toBeGreaterThan(0);
    expect(crossfade(false).transition.duration).toBeLessThan(RESIZE_SECONDS);
  });

  it("fades opacity and blur together", () => {
    const fade = crossfade(false);
    expect(fade.initial).toEqual({ opacity: 0, filter: "blur(3px)" });
    expect(fade.animate).toEqual({ opacity: 1, filter: "blur(0px)" });
    expect(fade.exit).toEqual(fade.initial);
  });
});
