import { describe, expect, it } from "vitest";
import { nearest, strict } from "./nearest";

describe("nearest", () => {
  it("finds a close misspelling", () => {
    expect(nearest("crst", ["crest", "trough", "start"])).toEqual(["crest"]);
  });

  it("ignores case and matches a name inside a longer one", () => {
    expect(nearest("WAVE", ["wave1", "charge1"])).toEqual(["wave1"]);
  });

  it("returns nothing when no option is close", () => {
    expect(nearest("zzz", ["crest"])).toEqual([]);
  });
});

describe("strict", () => {
  it("names the nearest key when code asks for one that does not exist", () => {
    const api = strict({ heart: 1 }, "kit part") as Record<string, unknown>;
    expect(() => api.hart).toThrow(/did you mean heart/);
  });

  it("leaves promise and serialisation probes alone", () => {
    const api = strict({ a: 1 }, "x") as Record<string, unknown>;
    expect(api.then).toBeUndefined();
    expect(api.toJSON).toBeUndefined();
  });

  it("still returns keys that exist", () => {
    expect(strict({ a: 1 }, "x").a).toBe(1);
  });
});
