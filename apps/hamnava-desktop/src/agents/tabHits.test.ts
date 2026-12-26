// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { collectTabRects } from "./tabHits";

const stubRect = (
  el: HTMLElement,
  left: number,
  top: number,
  width: number,
  height: number,
): void => {
  el.getBoundingClientRect = () =>
    ({
      left,
      top,
      width,
      height,
      x: left,
      y: top,
      right: left + width,
      bottom: top + height,
      toJSON() {},
    }) as DOMRect;
};

const tab = (id: string | null): HTMLElement => {
  const el = document.createElement("div");
  if (id !== null) el.setAttribute("data-worker-id", id);
  return el;
};

it("returns one rect per worker tab in DOM order with the measured values", () => {
  const root = document.createElement("div");
  const a = tab("w2");
  const b = tab("w1");
  stubRect(a, 10, 4, 100, 30);
  stubRect(b, 12, 40, 90, 28);
  root.append(a, b);
  expect(collectTabRects(root)).toEqual([
    { id: "w2", x: 10, y: 4, width: 100, height: 30 },
    { id: "w1", x: 12, y: 40, width: 90, height: 28 },
  ]);
});

it("ignores elements without a data-worker-id", () => {
  const root = document.createElement("div");
  const plain = tab(null);
  const real = tab("w1");
  stubRect(plain, 0, 0, 5, 5);
  stubRect(real, 1, 2, 3, 4);
  root.append(plain, real);
  expect(collectTabRects(root)).toEqual([
    { id: "w1", x: 1, y: 2, width: 3, height: 4 },
  ]);
});

it("returns an empty list for an empty root", () => {
  expect(collectTabRects(document.createElement("div"))).toEqual([]);
});

describe("collectTabRects with a clip", () => {
  it("cuts a tab half scrolled out of the clip to its visible part", () => {
    const root = document.createElement("div");
    const clip = document.createElement("div");
    const a = tab("w1");
    stubRect(clip, 0, 0, 200, 100);
    stubRect(a, 10, 80, 100, 40);
    root.append(a);
    expect(collectTabRects(root, clip)).toEqual([
      { id: "w1", x: 10, y: 80, width: 100, height: 20 },
    ]);
  });

  it("drops a tab fully outside the clip", () => {
    const root = document.createElement("div");
    const clip = document.createElement("div");
    const a = tab("w1");
    const b = tab("w2");
    stubRect(clip, 0, 0, 200, 100);
    stubRect(a, 10, 150, 100, 40);
    stubRect(b, 10, 10, 100, 30);
    root.append(a, b);
    expect(collectTabRects(root, clip)).toEqual([
      { id: "w2", x: 10, y: 10, width: 100, height: 30 },
    ]);
  });

  it("leaves rects unchanged without a clip", () => {
    const root = document.createElement("div");
    const a = tab("w1");
    stubRect(a, 10, 150, 100, 40);
    root.append(a);
    expect(collectTabRects(root)).toEqual([
      { id: "w1", x: 10, y: 150, width: 100, height: 40 },
    ]);
  });
});
