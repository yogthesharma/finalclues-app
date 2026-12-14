/**
 * Short, quiet cues when a live meeting starts and ends.
 *
 * The tones are synthesised with Web Audio (no audio files): a soft rising
 * pair for "started", a falling pair for "ended". They are kept short and
 * low so a microphone near the speakers barely picks them up. The choice is
 * stored on this device only and can be switched off in Settings.
 */

import { useSyncExternalStore } from "react";

const STORAGE_KEY = "fclues-sounds";
const VOLUME = 0.06;
const NOTE_S = 0.14;
const GAP_S = 0.09;

type Cue = "start" | "end";

const NOTES: Record<Cue, [number, number]> = {
  // E5 → A5 (up) and A5 → E5 (down).
  start: [659.25, 880],
  end: [880, 659.25],
};

const listeners = new Set<() => void>();

export function soundsEnabled(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) !== "off";
  } catch {
    return true;
  }
}

export function setSoundsEnabled(enabled: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, enabled ? "on" : "off");
  } catch {
    // Storage unavailable: the choice lasts for this page only.
  }
  listeners.forEach((listener) => listener());
}

export function useSoundsEnabled(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    soundsEnabled,
    () => true,
  );
}

let context: AudioContext | null = null;

function audio(): AudioContext | null {
  if (typeof window === "undefined") return null;
  const Ctor =
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: typeof AudioContext })
      .webkitAudioContext;
  if (!Ctor) return null;
  context ??= new Ctor();
  return context;
}

/** The [start, frequency] schedule of one cue, in seconds from now. */
export function cueSchedule(cue: Cue): { at: number; frequency: number }[] {
  const [first, second] = NOTES[cue];
  return [
    { at: 0, frequency: first },
    { at: NOTE_S + GAP_S, frequency: second },
  ];
}

export function playCue(cue: Cue): void {
  if (!soundsEnabled()) return;
  const ctx = audio();
  if (!ctx) return;
  try {
    if (ctx.state === "suspended") void ctx.resume();
    const now = ctx.currentTime;
    for (const note of cueSchedule(cue)) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = note.frequency;
      const start = now + note.at;
      gain.gain.setValueAtTime(0, start);
      gain.gain.linearRampToValueAtTime(VOLUME, start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + NOTE_S);
      osc.connect(gain).connect(ctx.destination);
      osc.start(start);
      osc.stop(start + NOTE_S + 0.02);
    }
  } catch {
    // A cue is never worth an error.
  }
}

/** Which cue a change of live meeting should play, if any. */
export function cueForMeetingChange(
  previous: string,
  next: string,
): Cue | null {
  if (previous === next) return null;
  if (!previous && next) return "start";
  if (previous && !next) return "end";
  return "start"; // one meeting replaced by another: the new one started
}
