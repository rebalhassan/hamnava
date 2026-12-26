import { describe, expect, it } from "vitest";
import { paramRange, runChunk } from "./chunk";

describe("runChunk", () => {
  it("gives the code its API by name", () => {
    const state: Record<string, number> = {};
    expect(runChunk("state.sum = a + b", { state, a: 2, b: 3 })).toBeNull();
    expect(state.sum).toBe(5);
  });

  it("reports a throw or a syntax error instead of raising it", () => {
    expect(runChunk("throw new Error('no piston')", {})).toBe("no piston");
    expect(runChunk("missing.thing()", {})).toContain("missing");
    expect(runChunk("const = ;", {})).not.toBeNull();
  });

  it("hides globals the API shadows", () => {
    expect(runChunk("if (window !== undefined) throw new Error('leak')", { window: undefined })).toBeNull();
  });
});

describe("paramRange", () => {
  it("clamps the value into the range", () => {
    expect(paramRange(0, 10, 99)).toEqual([0, 10, 10]);
    expect(paramRange(-5, 5, -9)).toEqual([-5, 5, -5]);
    expect(paramRange(1, 2, 1.5)).toEqual([1, 2, 1.5]);
  });

  it("falls back to 0..1 for a range that cannot make a slider", () => {
    expect(paramRange(5, 5, 5)).toEqual([0, 1, 1]);
    expect(paramRange(NaN, Infinity, NaN)).toEqual([0, 1, 0]);
  });
  it("lets element code declare a name the API also has", () => {
    expect(runChunk("const top = 1; const state = 2; if (top + state !== 3) throw new Error('bad');", { top: undefined, state: {} })).toBeNull();
  });
});
