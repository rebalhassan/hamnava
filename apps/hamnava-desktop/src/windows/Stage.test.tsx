// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { loadTune } from "../stage/tune";
import { Stage } from "./Stage";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, fn: (event: { payload: unknown }) => void) => {
    ipc.handlers.set(name, fn);
    return () => ipc.handlers.delete(name);
  },
}));

const calls = (name: string) => ipc.invoke.mock.calls.filter(([each]) => each === name).length;
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const send = (name: string, payload: unknown) => act(async () => ipc.handlers.get(name)?.({ payload }));
const note = (place: number) => fireEvent.click(screen.getByRole("button", { name: `Note ${place}` }));

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  localStorage.clear();
  ipc.handlers.clear();
  ipc.invoke.mockReset();
  ipc.invoke.mockImplementation(async (name: string) => (name === "stage_ready" ? { clock: null } : undefined));
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("ends when someone switches to another app, but not for a passing blur", async () => {
  render(<Stage />);
  await pass(5000);
  fireEvent.blur(window);
  await pass(400);
  expect(calls("stage_close")).toBe(0);
  vi.mocked(document.hasFocus).mockReturnValue(false);
  fireEvent.blur(window);
  await pass(400);
  expect(ipc.invoke).toHaveBeenCalledWith("stage_close", { left: true });
});

it("steps back and keeps the microphone off when it never got the focus", async () => {
  vi.mocked(document.hasFocus).mockReturnValue(false);
  render(<Stage />);
  await pass(8000);
  expect(calls("stage_step_back")).toBe(1);
  expect(calls("stage_listen")).toBe(0);
  expect(screen.getByText("Click any 3 notes.")).toBeTruthy();
});

it("opens the microphone only after the pet has hummed", async () => {
  render(<Stage />);
  await pass(5000);
  expect(screen.getByText("Hum this back to me.")).toBeTruthy();
  expect(calls("stage_listen")).toBe(0);
  await pass(2500);
  expect(calls("stage_listen")).toBe(1);
});

it("makes a tune from a hum, then offers setup", async () => {
  render(<Stage />);
  await pass(8000);
  for (const hz of [261.63, 329.63, 392])
    for (let reading = 0; reading < 8; reading++) {
      await pass(40);
      await send("hum", { hz, level: 0.1 });
    }
  expect(loadTune()).toEqual([60, 64, 67]);
  await pass(700);
  expect(screen.getByText("That's ours now.")).toBeTruthy();
  await pass(3100);
  fireEvent.click(screen.getByRole("button", { name: "Help Hamnava get set up" }));
  expect(calls("stage_close")).toBe(1);
});

it("switches to clicking: the microphone goes off and later hums are ignored", async () => {
  render(<Stage />);
  await pass(8000);
  note(1);
  expect(calls("stage_hush")).toBe(1);
  for (let reading = 0; reading < 30; reading++) {
    await pass(40);
    await send("hum", { hz: 440, level: 0.1 });
  }
  expect(loadTune()).toBeNull();
  note(3);
  fireEvent.keyDown(window, { key: "5" });
  expect(loadTune()).toEqual([60, 64, 69]);
});

it("still works without a microphone", async () => {
  render(<Stage />);
  await pass(8000);
  await send("hum-ended", false);
  expect(screen.getByText("I can't hear your microphone.")).toBeTruthy();
  [2, 2, 2].forEach(note);
  expect(loadTune()).toEqual([62, 62, 62]);
});

it("can be skipped from the first moment, and closes if it can't start", async () => {
  render(<Stage />);
  await pass(10);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(calls("stage_close")).toBe(1);
  cleanup();
  ipc.invoke.mockImplementation(async (name: string) => {
    if (name === "stage_ready") throw new Error("no window");
  });
  render(<Stage />);
  await pass(10);
  expect(calls("stage_close")).toBe(2);
});
