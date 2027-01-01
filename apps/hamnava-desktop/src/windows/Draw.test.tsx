// @vitest-environment jsdom
import { StrictMode } from "react";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Draw } from "./Draw";

const tauri = vi.hoisted(() => ({ handler: null as null | ((e: { payload: unknown }) => void), invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_name: string, handler: (e: { payload: unknown }) => void) => { tauri.handler = handler; return Promise.resolve(() => {}); },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));

const payload = (generation: number, overrides = {}) => ({
  generation, x: 0, y: 0, width: 3840, height: 2160, scale: 2, hold_ms: 1000,
  shapes: [
    { kind: "arrow", points: [[1000, 1000], [5000, 5000]], text: "" },
    { kind: "label", points: [[5000, 5000]], text: "<img src=x onerror=alert(1)>" },
  ],
  ...overrides,
});
const send = async (p: unknown) => { await act(async () => tauri.handler!({ payload: p })); };

beforeEach(() => {
  vi.useFakeTimers();
  tauri.invoke.mockReset().mockResolvedValue(undefined);
  // jsdom has no SVG text metrics; actual glyph bounds are covered by test:draw.
  Object.defineProperty(SVGElement.prototype, "getBBox", {
    configurable: true,
    value: () => new DOMRect(0, -15, 400, 20),
  });
});
afterEach(() => {
  cleanup();
  Reflect.deleteProperty(SVGElement.prototype, "getBBox");
  vi.useRealTimers();
});

it("renders strokes and labels as plain text", async () => {
  const { container } = render(<Draw />);
  await send(payload(1));
  expect(container.querySelectorAll("path.draw-stroke").length).toBe(1);
  expect(container.querySelector("text")!.textContent).toBe("<img src=x onerror=alert(1)>");
  expect(container.querySelector("img")).toBeNull();
});

it("dims the screen around a spotlight with one padded hole and no stroke", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, { shapes: [{ kind: "spotlight", points: [[1000, 1000], [2000, 2000]], text: "Save" }] }));
  const hole = container.querySelector("mask rect.draw-spot-hole")!;
  // 10% of 3840 is 384, less 8px of padding at scale 2.
  expect(hole.getAttribute("x")).toBe("368");
  expect(hole.getAttribute("width")).toBe(String(384 + 32));
  expect(container.querySelector("rect.draw-spot-dim")!.getAttribute("mask")).toBe("url(#draw-spot-1)");
  expect(container.querySelector("path.draw-stroke")).toBeNull();
  expect(container.querySelector(".draw-pill text")!.textContent).toBe("Save");
});

it("strokes scale with the monitor's scale factor", async () => {
  const { container } = render(<Draw />);
  await send(payload(1));
  expect(container.querySelector("svg")!.getAttribute("viewBox")).toBe("0 0 3840 2160");
  expect((container.querySelector("path.draw-stroke") as SVGPathElement).style.strokeWidth).toBe("6");
  expect((container.querySelector("path.draw-halo") as SVGPathElement).style.strokeWidth).toBe("12");
});

it("keeps edge labels inside the monitor using native glyph bounds", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, { shapes: [{ kind: "label", points: [[10000, 0]], text: "Edge" }] }));
  expect(container.querySelector("text")!.getAttribute("transform")).toBe("translate(3432 23) scale(1)");
});

it("hides after hold plus fade with its own generation", async () => {
  render(<Draw />);
  await send(payload(7));
  await act(async () => { vi.advanceTimersByTime(1000 + 300); });
  expect(tauri.invoke).toHaveBeenCalledWith("draw_hide", { generation: 7 });
});

it("a newer drawing cancels the older hide", async () => {
  render(<Draw />);
  await send(payload(1));
  await act(async () => { vi.advanceTimersByTime(900); });
  await send(payload(2));
  await act(async () => { vi.advanceTimersByTime(600); });
  expect(tauri.invoke).not.toHaveBeenCalledWith("draw_hide", { generation: 1 });
});

it("an empty drawing clears right away", async () => {
  render(<Draw />);
  await send(payload(3, { shapes: [] }));
  await act(async () => { vi.advanceTimersByTime(300); });
  expect(tauri.invoke).toHaveBeenCalledWith("draw_hide", { generation: 3 });
});

it("announces readiness after subscribing", async () => {
  render(<Draw />);
  await act(async () => {});
  expect(tauri.invoke).toHaveBeenCalledWith("draw_ready");
});

it("replaces a fading scene without inheriting its opacity transition", async () => {
  const { container } = render(<Draw />);
  await send(payload(1));
  const previous = container.querySelector("svg");
  await act(async () => { vi.advanceTimersByTime(1100); });
  await send(payload(2));
  expect(container.querySelector("svg")).not.toBe(previous);
  expect(container.querySelector("svg")!.getAttribute("data-leaving")).toBe("false");
  await act(async () => { vi.advanceTimersByTime(1300); });
  expect(tauri.invoke).toHaveBeenCalledWith("draw_hide", { generation: 2 });
  expect(tauri.invoke).not.toHaveBeenCalledWith("draw_hide", { generation: 1 });
});

it("fits all twelve staggered strokes before the shortest hold expires", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, {
    hold_ms: 500,
    shapes: Array.from({ length: 12 }, () => payload(1).shapes[0]),
  }));
  const strokes = [...container.querySelectorAll<SVGPathElement>(".draw-stroke")];
  expect(strokes).toHaveLength(12);
  for (const stroke of strokes) {
    expect(parseFloat(stroke.style.animationDelay) + parseFloat(stroke.style.animationDuration)).toBeLessThanOrEqual(500);
  }
});

it("an empty drawing removes the SVG immediately", async () => {
  const { container } = render(<Draw />);
  await send(payload(1));
  await send(payload(2, { shapes: [] }));
  expect(container.querySelector("svg")).toBeNull();
  expect(tauri.invoke).toHaveBeenCalledWith("draw_hide", { generation: 2 });
});

it("does not respond to late events or run timers after unmount", async () => {
  const { unmount } = render(<Draw />);
  await send(payload(1));
  unmount();
  await send(payload(2));
  await act(async () => { vi.advanceTimersByTime(5000); });
  expect(tauri.invoke).not.toHaveBeenCalledWith("draw_hide", expect.anything());
});

it("subscribes successfully under StrictMode", async () => {
  const { container } = render(<StrictMode><Draw /></StrictMode>);
  await send(payload(5));
  expect(container.querySelector(".draw-stroke")).not.toBeNull();
  expect(tauri.invoke).toHaveBeenCalledTimes(1);
  expect(tauri.invoke).toHaveBeenCalledWith("draw_ready");
});

it.each([1, 2])("uses a compact pointer and caption at monitor scale %s", async (scale) => {
  const { container } = render(<Draw />);
  await send(payload(1, { scale, shapes: [
    { kind: "point", points: [[5000, 5000]], text: "Here" },
    { kind: "label", points: [[2500, 2500]], text: "Annotation" },
  ] }));
  expect(container.querySelector(".draw-cursor")?.getAttribute("transform")).toBe(`scale(${scale * 20 / 24})`);
  expect(container.querySelector<SVGTextElement>(".draw-pill text")!.style.fontSize).toBe(`${13 * scale}px`);
  expect(container.querySelector<SVGTextElement>(".draw-label")!.style.fontSize).toBe(`${18 * scale}px`);
});

it("renders a disconnected underline for each wrapped line", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, { shapes: [{ kind: "underline", points: [[1000, 5000], [9000, 5000], [1000, 6000], [4000, 6000]], text: "" }] }));
  expect(container.querySelector(".draw-stroke")?.getAttribute("d")).toBe("M384,1080 L3456,1080 M384,1296 L1536,1296");
});

it("coordinates one pointer through a box drag and a later click", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, { hold_ms: 3000, shapes: [
    { kind: "box", points: [[1000, 1000], [4000, 4000]], text: "" },
    { kind: "click", points: [[8000, 6000]], text: "Save" },
  ] }));
  expect(container.querySelectorAll(".draw-cursor")).toHaveLength(1);
  const box = container.querySelector<SVGGElement>(".draw-box-grow")!;
  expect(box).not.toBeNull();
  expect(box.style.transformOrigin).toBe("384px 216px");
  const ripple = container.querySelector<SVGCircleElement>(".draw-click-ring")!;
  expect(ripple).not.toBeNull();
  expect(parseFloat(ripple.style.animationDelay)).toBeGreaterThan(
    parseFloat(box.style.animationDelay) + parseFloat(box.style.animationDuration),
  );
  expect(container.querySelector(".draw-press")).not.toBeNull();
  expect(container.textContent).toContain("Save");
});

it("pins the pointing text in a pill that rides with the pointer", async () => {
  const { container } = render(<Draw />);
  await send(payload(1, { shapes: [{ kind: "point", points: [[5000, 5000]], text: "Extensions" }] }));
  const pill = container.querySelector<SVGGElement>(".draw-pointer .draw-pill")!;
  expect(pill.textContent).toBe("Extensions");
  expect(pill.querySelector("rect")).not.toBeNull();
  // At scale 2 the 13 px font sets a 26 px line, padded to 46 px tall with fully round ends.
  expect(pill.querySelector("rect")!.getAttribute("rx")).toBe("23");
});

it("does not glide between same-sized monitors at different origins", async () => {
  const { container } = render(<Draw />);
  const shapes = [{ kind: "point", points: [[5000, 5000]], text: "Here" }];
  await send(payload(1, { shapes }));
  await send(payload(2, { x: -3840, shapes }));
  expect(container.querySelector(".draw-pointer-glide")).toBeNull();
});

it("a pointer glides from the previous pointer to the next spot", async () => {
  const { container } = render(<Draw />);
  const point = (u: number, text = "") => ({ kind: "point", points: [[u, 5000]], text });
  await send(payload(1, { shapes: [point(1000, "biceps")] }));
  expect(container.querySelector(".draw-cursor")).not.toBeNull();
  expect(container.querySelector(".draw-pointer-glide")).toBeNull();
  expect(container.textContent).toContain("biceps");
  await send(payload(2, { shapes: [point(6000)] }));
  const glide = container.querySelector<SVGGElement>(".draw-pointer-glide");
  // 50% of a 3840 px wide monitor further right: it starts 1920 px to the left.
  expect(glide?.style.getPropertyValue("--from-x")).toBe("-1920px");
});

// The release CSP blocks inline styles, so the glide must not depend on one.
it("installs the pointer route without an inline style", async () => {
  const sheets: string[] = [];
  vi.stubGlobal("CSSStyleSheet", class { replaceSync(css: string): void { sheets.push(css); } });
  Object.defineProperty(document, "adoptedStyleSheets", { configurable: true, writable: true, value: [] });
  try {
    const shapes = [{ kind: "click", points: [[5000, 5000]], text: "" }];
    const { container } = render(<Draw />);
    await send(payload(1, { shapes }));
    await send(payload(2, { shapes }));
    expect(container.querySelector("style")).toBeNull();
    expect(sheets[sheets.length - 1]).toContain("@keyframes draw-route-2");
    expect(sheets[sheets.length - 1]).toContain("scale(0.82)");
    expect(document.adoptedStyleSheets).toHaveLength(1);
  } finally {
    cleanup();
    Reflect.deleteProperty(document, "adoptedStyleSheets");
    vi.unstubAllGlobals();
  }
});
