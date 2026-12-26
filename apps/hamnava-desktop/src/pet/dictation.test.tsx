// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DictationNotice } from "./DictationNotice";
import { SoundBars } from "./SoundBars";
import { DICTATION, isDictating, useDictation } from "./useDictation";

const tauri = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));
beforeEach(() => { vi.useFakeTimers(); tauri.listen.mockResolvedValue(vi.fn()); });
afterEach(() => { cleanup(); vi.useRealTimers(); vi.resetAllMocks(); });

function Pet() {
  const { status, level } = useDictation();
  return isDictating(status)
    ? <SoundBars tone="dictation" label={DICTATION[status].label} level={level} />
    : <DictationNotice status={status} />;
}
function send(name: string, payload: unknown) {
  const handler = tauri.listen.mock.calls.find(([event]) => event === name)![1];
  act(() => handler({ payload }));
}
const swell = () => document.querySelector<HTMLElement>(".sound-bars span")!.style.transform;

it("shows green bars while dictating that grow with the voice, then clears", () => {
  render(<Pet />);
  expect(document.querySelector('.sound-bars[data-tone="dictation"]')).toBeNull();
  send("dictation-status", { generation: 1, status: "listening" });
  expect(screen.getByRole("status", { name: "Listening for dictation" })).toBeTruthy();
  const quiet = swell();
  send("dictation-level", 0.4);
  expect(swell()).not.toBe(quiet);
  send("dictation-status", { generation: 1, status: "finishing" });
  expect(swell()).toBe(quiet);
  send("dictation-status", { generation: 1, status: "idle" });
  expect(screen.queryByRole("status")).toBeNull();
});

it("says the text is copied without a review button, then goes away", () => {
  render(<Pet />);
  send("dictation-status", { generation: 2, status: "copied" });
  expect(screen.getByRole("status").textContent).toContain("Ctrl+V");
  expect(screen.queryByRole("button")).toBeNull();
  act(() => { vi.advanceTimersByTime(5_000); });
  expect(screen.queryByRole("status")).toBeNull();
});

it("ignores late events from an earlier dictation", () => {
  render(<Pet />);
  send("dictation-status", { generation: 4, status: "listening" });
  send("dictation-status", { generation: 3, status: "error" });
  expect(document.querySelector('.sound-bars[data-tone="dictation"]')).not.toBeNull();
});
