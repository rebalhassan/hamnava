import type { DrawShape } from "../types/core";
import { toPx, type Px } from "./geometry";

export interface TimedCue {
  startMs: number;
  actionAtMs: number;
  actionMs: number;
  endMs: number;
  at: Px | null;
  to: Px | null;
}

export interface PointerFrame { time: number; point: Px }

function spotCorner(shape: DrawShape, width: number, height: number): Px {
  const px = shape.points.map(p => toPx(p, width, height));
  return { x: Math.max(...px.map(p => p.x)), y: Math.max(...px.map(p => p.y)) };
}

/** A bounded scene timeline: one cursor, ordered actions, and time left to hold. */
export function timeline(shapes: DrawShape[], width: number, height: number, holdMs: number, from: Px | null) {
  let pointer = from;
  let elapsed = 0;
  const frames: PointerFrame[] = [];
  const cues = shapes.map((shape): TimedCue => {
    const movesPointer = shape.points.length > 0 && ["point", "click", "box", "spotlight"].includes(shape.kind);
    const at = !movesPointer ? null
      // The tip rests on the lit area's bottom-right corner, so the pointer never covers the target.
      : shape.kind === "spotlight" ? spotCorner(shape, width, height)
      : toPx(shape.points[0], width, height);
    const to = shape.kind === "box" ? toPx(shape.points[1], width, height) : at;
    const move = at && pointer ? 520 : 0;
    const action = shape.kind === "click" ? 460 : shape.kind === "point" || shape.kind === "label" ? 180 : 450;
    const cue = { startMs: elapsed, actionAtMs: elapsed + move, actionMs: action, endMs: elapsed + move + action, at, to };
    if (at && to) {
      // The previous action ends at this movement's start; fill idle gaps explicitly.
      if (!frames.length) frames.push({ time: 0, point: pointer ?? at });
      if (frames[frames.length - 1].time !== elapsed) {
        frames.push({ time: elapsed, point: pointer ?? at });
      }
      if (move) frames.push({ time: cue.actionAtMs, point: at });
      frames.push({ time: cue.endMs, point: to });
      pointer = to;
    }
    elapsed = cue.endMs;
    return cue;
  });
  const factor = Math.min(1, Math.max(1, holdMs - Math.min(200, holdMs * 0.2)) / Math.max(1, elapsed));
  return {
    cues: cues.map(cue => ({ ...cue, startMs: cue.startMs * factor, actionAtMs: cue.actionAtMs * factor, actionMs: cue.actionMs * factor, endMs: cue.endMs * factor })),
    frames: frames.map(frame => ({ ...frame, time: frame.time * factor })),
    duration: elapsed * factor,
    finalPointer: frames.length ? pointer : null,
  };
}
