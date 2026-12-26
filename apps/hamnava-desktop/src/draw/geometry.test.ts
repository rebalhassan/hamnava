import { describe, expect, it } from "vitest";
import { arrowPath, boxPath, ellipsePath, fitLabel, smoothPath, toPx } from "./geometry";

describe("geometry", () => {
  it.each([
    [{ x: 0, y: 0 }, { x: 4, y: 24, scale: 1 }],
    [{ x: 300, y: 0 }, { x: 96, y: 24, scale: 1 }],
    [{ x: 0, y: 100 }, { x: 4, y: 92, scale: 1 }],
    [{ x: 300, y: 100 }, { x: 96, y: 92, scale: 1 }],
  ])("fits a label at corner %j", (at, expected) => {
    expect(fitLabel(at, { x: 0, y: -20, width: 200, height: 24 }, 300, 100, 4)).toEqual(expected);
  });

  it("shrinks a long label to the available monitor width", () => {
    expect(fitLabel({ x: 300, y: 0 }, { x: 0, y: -20, width: 584, height: 24 }, 300, 100, 4))
      .toEqual({ x: 4, y: 14, scale: 0.5 });
  });

  it("handles zero-size text bounds without NaN", () => {
    expect(fitLabel({ x: 0, y: 0 }, { x: 0, y: 0, width: 0, height: 0 }, 300, 100, 4))
      .toEqual({ x: 4, y: 4, scale: 1 });
  });

  it("maps ten-thousandths to pixels", () => {
    expect(toPx([5000, 10000], 1920, 1080)).toEqual({ x: 960, y: 1080 });
  });

  it("smooth paths start at the first point and end at the last", () => {
    const d = smoothPath([{ x: 0, y: 0 }, { x: 10, y: 20 }, { x: 30, y: 5 }]);
    expect(d.startsWith("M0,0")).toBe(true);
    expect(d.trim().endsWith("30,5")).toBe(true);
    expect(d).not.toContain("NaN");
  });

  it("two points make a straight segment", () => {
    expect(smoothPath([{ x: 0, y: 0 }, { x: 10, y: 0 }])).toBe("M0,0 L10,0");
  });

  it("zero-length arrow produces no NaN", () => {
    expect(arrowPath({ x: 5, y: 5 }, { x: 5, y: 5 }, 20)).not.toContain("NaN");
  });

  it("arrow head is symmetric around the shaft", () => {
    const d = arrowPath({ x: 0, y: 0 }, { x: 100, y: 0 }, 20);
    const nums = d.match(/-?\d+(\.\d+)?/g)!.map(Number);
    // M0,0 L100,0 M l1x,l1y L100,0 L l2x,l2y
    expect(nums[5]).toBeCloseTo(-nums[9]);
  });

  it("boxes and ellipses use the two corners in any order", () => {
    expect(boxPath({ x: 10, y: 10 }, { x: 0, y: 0 })).toBe("M0,0 H10 V10 H0 Z");
    expect(ellipsePath({ x: 0, y: 0 }, { x: 20, y: 10 })).toContain("A10,5");
  });
});
