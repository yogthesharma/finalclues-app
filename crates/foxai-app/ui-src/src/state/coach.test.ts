import { describe, expect, it } from "vitest";

import {
  applyCoachNote,
  applyCoachResolved,
  noteLocation,
  openCoachNotes,
  type CoachNote,
} from "./coach";

const NOTE = {
  id: "n7",
  turn_id: "t1",
  severity: "bug",
  title: "Off-by-one in pagination",
  path: "src/api/list.py",
  line: 58,
  markdown: "**What's wrong:** the loop starts at 1.",
};

describe("coach notes", () => {
  it("puts the newest note first", () => {
    let notes: CoachNote[] = [];
    notes = applyCoachNote(notes, NOTE);
    notes = applyCoachNote(notes, { ...NOTE, id: "n8", title: "Test fails", severity: "error" });
    expect(notes.map((note) => note.id)).toEqual(["n8", "n7"]);
    expect(noteLocation(notes[1])).toBe("src/api/list.py:58");
    expect(openCoachNotes(notes)).toBe(2);
  });

  it("updates a repeated note in place and keeps its resolved flag", () => {
    let notes = applyCoachNote([], NOTE);
    notes = applyCoachResolved(notes, "n7");
    notes = applyCoachNote(notes, { ...NOTE, markdown: "Still failing." });
    expect(notes[0].markdown).toBe("Still failing.");
    expect(notes[0].resolved).toBe(true);
    expect(openCoachNotes(notes)).toBe(0);
  });

  it("drops next steps, tips and unknown severities", () => {
    for (const severity of ["next", "tip", "future"]) {
      expect(applyCoachNote([], { id: "n1", severity, title: "x", markdown: "y" })).toEqual([]);
    }
  });

  it("keeps the fixed code and normalizes the optional location", () => {
    const notes = applyCoachNote([], {
      id: "n1",
      severity: "error",
      title: "x",
      markdown: "y",
      code: "x = 1",
      lang: "python",
    });
    expect(notes[0].code).toBe("x = 1");
    expect(notes[0].lang).toBe("python");
    expect(notes[0].path).toBe("");
    expect(notes[0].line).toBe(0);
    expect(noteLocation(notes[0])).toBe("");
  });

  it("ignores notes without an id or content", () => {
    expect(applyCoachNote([], {})).toEqual([]);
    expect(applyCoachNote([], { id: "n1" })).toEqual([]);
    expect(applyCoachResolved([], "")).toEqual([]);
  });
});
