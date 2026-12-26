import { describe, expect, it } from "vitest";
import { STROKE_PAD_PX, strokeToFractions } from "./selection";

const view = { width: 1000, height: 500 };
const P = STROKE_PAD_PX;

describe("strokeToFractions", () => {
  it("boxes every point of a circle, padded, as fractions of the viewport", () => {
    const circle = [
      { x: 300, y: 100 },
      { x: 400, y: 200 },
      { x: 300, y: 300 },
      { x: 200, y: 200 },
    ];
    const box = strokeToFractions(circle, view);
    expect(box?.x).toBeCloseTo((200 - P) / 1000);
    expect(box?.y).toBeCloseTo((100 - P) / 500);
    expect(box?.width).toBeCloseTo((200 + 2 * P) / 1000);
    expect(box?.height).toBeCloseTo((200 + 2 * P) / 500);
  });

  it("gives the same box for a stroke drawn backwards", () => {
    const forward = [{ x: 100, y: 100 }, { x: 300, y: 250 }];
    expect(strokeToFractions([...forward].reverse(), view)).toEqual(
      strokeToFractions(forward, view),
    );
  });

  it("clamps a stroke that runs off the screen", () => {
    expect(strokeToFractions([{ x: -50, y: -50 }, { x: 5000, y: 5000 }], view)).toEqual({
      x: 0,
      y: 0,
      width: 1,
      height: 1,
    });
  });

  it("keeps a flat underline by padding its height", () => {
    const box = strokeToFractions([{ x: 100, y: 200 }, { x: 400, y: 200 }], view);
    expect(box?.height).toBeCloseTo((2 * P) / 500);
  });

  it("treats a click or a tiny wiggle as no selection", () => {
    expect(strokeToFractions([{ x: 10, y: 10 }], view)).toBeNull();
    expect(strokeToFractions([{ x: 10, y: 10 }, { x: 13, y: 12 }], view)).toBeNull();
    expect(strokeToFractions([], view)).toBeNull();
  });
});
