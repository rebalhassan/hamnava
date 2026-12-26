import { expect, it } from "vitest";
import { timeline } from "./timeline";
import type { DrawShape } from "../types/core";

const cues: DrawShape[] = [
  { kind: "box", points: [[1000, 1000], [4000, 4000]], text: "" },
  { kind: "click", points: [[8000, 6000]], text: "Save" },
];

it("moves to the box, drags it, then arrives before clicking", () => {
  const result = timeline(cues, 1000, 500, 3000, { x: 0, y: 0 });
  const [box, click] = result.cues;
  expect(box.actionAtMs).toBe(520);
  expect(box.actionMs).toBe(450);
  expect(click.startMs).toBe(970);
  expect(click.actionAtMs).toBe(1490);
  expect(result.frames.map(f => [f.time, f.point.x, f.point.y])).toEqual([
    [0, 0, 0], [520, 100, 50], [970, 400, 200],
    [1490, 800, 300], [1950, 800, 300],
  ]);
});

it("rests the pointer on a spotlight's bottom-right corner, off the target", () => {
  const result = timeline([{ kind: "spotlight", points: [[4000, 6000], [2000, 2000]], text: "Save" }], 1000, 500, 3000, { x: 0, y: 0 });
  expect(result.finalPointer).toEqual({ x: 400, y: 300 });
  expect(result.cues[0].actionAtMs).toBe(520);
});

it("anchors a first pointer from the start even after an earlier non-pointer shape", () => {
  const result = timeline([
    { kind: "arrow", points: [[0, 0], [5000, 5000]], text: "" },
    { kind: "point", points: [[2500, 7500]], text: "Here" },
  ], 1000, 500, 3000, null);
  expect(result.frames[0]).toEqual({ time: 0, point: { x: 250, y: 375 } });
});

it("fits twelve mixed pointer actions inside a 500ms scene with time to hold", () => {
  const result = timeline(Array.from({ length: 12 }, (_, i) => cues[i % 2]), 1000, 500, 500, null);
  expect(result.duration).toBeLessThanOrEqual(400.001);
  for (const cue of result.cues) {
    expect(cue.actionMs).toBeGreaterThan(0);
    expect(cue.actionAtMs).toBeGreaterThanOrEqual(cue.startMs);
    expect(cue.endMs).toBeLessThanOrEqual(400.001);
  }
  expect(result.frames[result.frames.length - 1]?.point).toEqual({ x: 800, y: 300 });
});
