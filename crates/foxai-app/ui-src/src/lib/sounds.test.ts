import { describe, expect, it } from "vitest";

import { cueForMeetingChange, cueSchedule } from "./sounds";

describe("meeting sounds", () => {
  it("plays start when a live meeting appears and end when it goes", () => {
    expect(cueForMeetingChange("", "m1")).toBe("start");
    expect(cueForMeetingChange("m1", "")).toBe("end");
    expect(cueForMeetingChange("m1", "m1")).toBeNull();
    expect(cueForMeetingChange("", "")).toBeNull();
    expect(cueForMeetingChange("m1", "m2")).toBe("start");
  });

  it("rises for start and falls for end", () => {
    const [a, b] = cueSchedule("start");
    expect(b.frequency).toBeGreaterThan(a.frequency);
    const [c, d] = cueSchedule("end");
    expect(d.frequency).toBeLessThan(c.frequency);
    expect(b.at).toBeGreaterThan(0);
  });
});
