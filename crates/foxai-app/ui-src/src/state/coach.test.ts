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
    notes = applyCoachNote(notes, { ...NOTE, id: "n8", title: "Add an index", severity: "next" });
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

  it("normalizes severity and optional location", () => {
    const notes = applyCoachNote([], { id: "n1", severity: "future", title: "x", markdown: "y" });
    expect(notes[0].severity).toBe("tip");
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
