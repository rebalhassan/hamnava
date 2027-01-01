// @vitest-environment jsdom
import { beforeEach, expect, it } from "vitest";
import { HumTracker, toTune } from "./hum";
import { tuneLine } from "./line";
import { harmony, loadTune, saveTune, SCALE } from "./tune";

const hz = (midi: number): number => 440 * 2 ** ((midi - 69) / 12);

/** Feeds `[midi or null, milliseconds]` runs as readings 40 ms apart; returns the end time. */
function sing(tracker: HumTracker, runs: [number | null, number][], from = 0): number {
  let now = from;
  for (const [midi, ms] of runs)
    for (const end = now + ms; now < end; now += 40) tracker.push(midi === null ? null : hz(midi), now);
  return now;
}

beforeEach(() => localStorage.clear());

it("hears three held notes and ends there", () => {
  const tracker = new HumTracker();
  const end = sing(tracker, [[60, 400], [64, 400], [67, 400]]);
  expect(tracker.notes.map(Math.round)).toEqual([60, 64, 67]);
  expect(tracker.done(end)).toBe(true);
});

it("counts a wobbling note once, and a repeated one twice after a breath", () => {
  const tracker = new HumTracker();
  sing(tracker, [[60, 300], [60.6, 300], [59.5, 300]]);
  expect(tracker.notes).toHaveLength(1);
  sing(tracker, [[null, 240], [60, 300]], 900);
  expect(tracker.notes).toHaveLength(2);
});

it("ignores a slide and a short blip", () => {
  const tracker = new HumTracker();
  sing(tracker, [60, 61, 62, 63, 64, 65, 66].map((note): [number, number] => [note, 80]));
  expect(tracker.notes).toEqual([]);
});

it("ends a shorter tune on silence, and silence alone never ends", () => {
  const tracker = new HumTracker();
  const end = sing(tracker, [[null, 3000]]);
  expect(tracker.done(end)).toBe(false);
  const quiet = sing(tracker, [[55, 400], [null, 1400]], end);
  expect(tracker.done(quiet)).toBe(true);
});

it("moves a deep or high hum by octaves only", () => {
  expect(toTune([41.1, 45, 47.9])).toEqual([65, 69, 72]);
  expect(toTune([])).toEqual([]);
});

it("harmonises within the major scale of the first note", () => {
  const major = [0, 2, 4, 5, 7, 9, 11];
  for (const note of SCALE) expect(major).toContain((((harmony(note, 60) - 60) % 12) + 12) % 12);
});

it("keeps a tune and rejects a damaged one", () => {
  saveTune([60, 64]);
  expect(loadTune()).toEqual([60, 64]);
  for (const junk of ["{", "[]", '["60"]', "[1e9]", "[60,60,60,60]", "null"]) {
    localStorage.setItem("hamnava.tune", junk);
    expect(loadTune()).toBeNull();
  }
});

it("draws one finite line for any tune, a single note included", () => {
  const clock = { x: 1808, y: 1032, width: 104, height: 48 };
  for (const notes of [[60], [60, 60, 60], [60, 67, 64]]) {
    const line = tuneLine(notes, clock, { width: 1920, height: 1080 });
    expect(line).not.toMatch(/NaN|Infinity/);
    expect(line.match(/ A/g)).toHaveLength(2);
  }
});
