// @vitest-environment jsdom
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { usePetClickThrough } from "./usePetClickThrough";

const native = vi.hoisted(() => ({
  cursorPosition: vi.fn(),
  outerPosition: vi.fn(),
  scaleFactor: vi.fn(),
  setIgnoreCursorEvents: vi.fn(),
}));
vi.mock("@tauri-apps/api/window", () => ({
  cursorPosition: native.cursorPosition,
  getCurrentWindow: () => native,
}));
function Fixture() {
  const root = useRef<HTMLDivElement>(null);
  usePetClickThrough(root);
  return <div ref={root}><div className="pet-above"><div className="bubble" /></div><div className="pet-sprite" /><div className="pet-below"><form /></div></div>;
}
function rect(left: number, top: number, width: number, height: number): DOMRect {
  return { left, top, right: left + width, bottom: top + height, width, height, x: left, y: top, toJSON: () => ({}) };
}
async function tick() {
  await act(async () => vi.advanceTimersByTimeAsync(50));
}
beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Windows NT 10.0");
  native.cursorPosition.mockResolvedValue({ x: 210, y: 410 });
  native.outerPosition.mockResolvedValue({ x: 200, y: 400 });
  native.scaleFactor.mockResolvedValue(2);
  native.setIgnoreCursorEvents.mockResolvedValue(undefined);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.className === "pet-sprite") return rect(132, 60, 96, 96);
    if (this.className === "bubble") return rect(8, 8, 344, 40);
    return rect(8, 168, 344, 44);
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

it.each(["Windows NT 10.0", "Macintosh; Intel Mac OS X"])("passes transparent gaps through and restores visible controls on %s, respecting DPI", async (platform) => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(platform);
  render(<Fixture />);
  await tick(); // logical (5,5): outside visible pieces
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
  native.cursorPosition.mockResolvedValue({ x: 500, y: 600 }); // logical (150,100): sprite
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  native.cursorPosition.mockResolvedValue({ x: 240, y: 640 }); // logical (20,120): beside sprite
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
  native.cursorPosition.mockResolvedValue({ x: 240, y: 760 }); // logical (20,180): bar
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
});

it("does not change Linux input handling", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("X11; Linux x86_64");
  render(<Fixture />);
  await tick();
  expect(native.cursorPosition).not.toHaveBeenCalled();
  expect(native.setIgnoreCursorEvents).not.toHaveBeenCalled();
});

it("keeps a pointer press interactive until release, and restores clicks on cleanup", async () => {
  native.cursorPosition.mockResolvedValue({ x: 500, y: 600 });
  const { unmount } = render(<Fixture />);
  await tick();
  fireEvent.pointerDown(document.querySelector(".pet-sprite")!, { buttons: 1 });
  native.cursorPosition.mockResolvedValue({ x: 210, y: 410 });
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  fireEvent.pointerUp(window);
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
  unmount();
  await act(async () => {});
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  expect(vi.getTimerCount()).toBe(0);
});

it("does not reconfigure the native window when hit testing is unchanged", async () => {
  render(<Fixture />);
  await tick();
  await tick();
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenCalledTimes(1);
});

it("restores input even if an in-flight ignore write completes after unmount", async () => {
  let finish!: () => void;
  native.setIgnoreCursorEvents.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
  const { unmount } = render(<Fixture />);
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
  unmount();
  await act(async () => { finish(); });
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  expect(vi.getTimerCount()).toBe(0);
});

it("releases the drag lock on a move with no buttons after a native drag consumes pointerup", async () => {
  native.cursorPosition.mockResolvedValue({ x: 500, y: 600 });
  render(<Fixture />);
  await tick();
  fireEvent.pointerDown(document.querySelector(".pet-sprite")!);
  native.cursorPosition.mockResolvedValue({ x: 210, y: 410 });
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  fireEvent(window, new MouseEvent("pointermove", { buttons: 0 }));
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
});

it("fails open if native cursor polling fails and retries", async () => {
  native.cursorPosition.mockRejectedValueOnce(new Error("cursor unavailable"));
  render(<Fixture />);
  // Flush the initial failed poll without also running its 50ms retry.
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(false);
  await tick();
  expect(native.setIgnoreCursorEvents).toHaveBeenLastCalledWith(true);
});
