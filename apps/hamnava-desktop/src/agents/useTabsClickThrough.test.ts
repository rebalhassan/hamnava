// @vitest-environment jsdom
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { createElement, useRef, type ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { agentsSetInteractive } from "../bridge/coreCommands";
import { hitsAny, useTabsClickThrough } from "./useTabsClickThrough";

const native = vi.hoisted(() => ({
  cursorPosition: vi.fn(),
  outerPosition: vi.fn(),
  scaleFactor: vi.fn(),
}));
vi.mock("@tauri-apps/api/window", () => ({
  cursorPosition: native.cursorPosition,
  getCurrentWindow: () => ({
    outerPosition: native.outerPosition,
    scaleFactor: native.scaleFactor,
  }),
}));
vi.mock("../bridge/coreCommands", () => ({
  agentsSetInteractive: vi.fn(async () => {}),
}));

const setInteractive = vi.mocked(agentsSetInteractive);

type Box = {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
};
const box = (left: number, top: number, width: number, height: number): Box => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
  width,
  height,
});

describe("hitsAny", () => {
  const rects = [box(10, 4, 100, 30)];

  it("includes the left and top edges", () => {
    expect(hitsAny(10, 4, rects)).toBe(true);
  });

  it("excludes the right and bottom edges", () => {
    expect(hitsAny(110, 10, rects)).toBe(false);
    expect(hitsAny(50, 34, rects)).toBe(false);
    expect(hitsAny(109.9, 33.9, rects)).toBe(true);
  });

  it("misses points outside every rect", () => {
    expect(hitsAny(9, 10, rects)).toBe(false);
    expect(hitsAny(50, 3, rects)).toBe(false);
  });

  it("ignores rects no wider or taller than 1px", () => {
    expect(hitsAny(5, 5, [box(0, 0, 1, 50)])).toBe(false);
    expect(hitsAny(5, 5, [box(0, 0, 50, 1)])).toBe(false);
    expect(hitsAny(5, 5, [box(0, 0, 0, 0)])).toBe(false);
  });

  it("checks every rect", () => {
    expect(hitsAny(205, 5, [box(0, 0, 50, 50), box(200, 0, 20, 20)])).toBe(true);
  });
});

function Fixture(): ReactElement {
  const root = useRef<HTMLDivElement>(null);
  useTabsClickThrough(root);
  return createElement(
    "div",
    { ref: root },
    createElement("button", { "data-worker-id": "w1" }),
  );
}

// Origin (1920, 0) at scale 1.5: CSS (20, 10) is physical (1950, 15).
const OVER = { x: 1920 + 1.5 * 20, y: 1.5 * 10 };
const AWAY = { x: 1920 + 1.5 * 400, y: 1.5 * 300 };

const originalUa = Object.getOwnPropertyDescriptor(Navigator.prototype, "userAgent");
const stubUa = (ua: string): void => {
  Object.defineProperty(navigator, "userAgent", { value: ua, configurable: true });
};
const step = async (): Promise<void> => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60);
  });
};

beforeEach(() => {
  vi.useFakeTimers();
  setInteractive.mockClear();
  native.cursorPosition.mockReset().mockResolvedValue(OVER);
  native.outerPosition.mockReset().mockResolvedValue({ x: 1920, y: 0 });
  native.scaleFactor.mockReset().mockResolvedValue(1.5);
  stubUa("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement): DOMRect {
      const b = this.hasAttribute("data-worker-id") ? box(10, 4, 100, 30) : box(0, 0, 0, 0);
      return { ...b, x: b.left, y: b.top, toJSON: () => ({}) };
    },
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
  // Remove the instance override so the prototype getter is visible again.
  Reflect.deleteProperty(navigator, "userAgent");
  if (originalUa === undefined) return;
  Object.defineProperty(Navigator.prototype, "userAgent", originalUa);
});

describe("useTabsClickThrough", () => {
  it("turns interaction on when the cursor is over a tab", async () => {
    render(createElement(Fixture));
    await step();
    expect(setInteractive).toHaveBeenCalledWith(true);
  });

  it("turns interaction off when the cursor moves away", async () => {
    render(createElement(Fixture));
    await step();
    native.cursorPosition.mockResolvedValue(AWAY);
    await step();
    expect(setInteractive).toHaveBeenLastCalledWith(false);
  });

  it("sends the first answer even when it is false", async () => {
    native.cursorPosition.mockResolvedValue(AWAY);
    render(createElement(Fixture));
    await step();
    expect(setInteractive).toHaveBeenCalledTimes(1);
    expect(setInteractive).toHaveBeenCalledWith(false);
  });

  it("does not repeat the call while the answer is unchanged", async () => {
    render(createElement(Fixture));
    await step();
    await step();
    await step();
    expect(setInteractive).toHaveBeenCalledTimes(1);
  });

  it("stays interactive while a pointer button is held and releases after pointerup", async () => {
    render(createElement(Fixture));
    await step();
    fireEvent.pointerDown(window);
    native.cursorPosition.mockResolvedValue(AWAY);
    await step();
    expect(setInteractive).toHaveBeenLastCalledWith(true);
    expect(setInteractive).toHaveBeenCalledTimes(1);
    fireEvent.pointerUp(window);
    await step();
    expect(setInteractive).toHaveBeenLastCalledWith(false);
  });

  it("stays click-through when the cursor position cannot be read", async () => {
    native.cursorPosition.mockRejectedValue(new Error("no cursor"));
    render(createElement(Fixture));
    await step();
    expect(setInteractive).toHaveBeenLastCalledWith(false);
    expect(setInteractive).not.toHaveBeenCalledWith(true);
  });

  it("sends false on unmount", async () => {
    const { unmount } = render(createElement(Fixture));
    await step();
    expect(setInteractive).toHaveBeenLastCalledWith(true);
    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(setInteractive).toHaveBeenLastCalledWith(false);
  });

  it("does nothing on Linux", async () => {
    stubUa("Mozilla/5.0 (X11; Linux x86_64)");
    render(createElement(Fixture));
    await step();
    expect(native.cursorPosition).not.toHaveBeenCalled();
    expect(setInteractive).not.toHaveBeenCalled();
  });
});
