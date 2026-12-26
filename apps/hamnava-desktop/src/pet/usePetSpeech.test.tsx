// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { usePetSpeech } from "./usePetSpeech";
const api = vi.hoisted(() => ({ speechError: () => "Speech failed.", ttsStatus: vi.fn(), ttsStop: vi.fn(), onSpeechEvent: vi.fn() }));
vi.mock("../bridge/ttsCommands", () => api);
let event: (value: any) => void;
const status = (generation?: number) => ({ active: generation ? { generation, state: "speaking", owner: { kind: "reply", messageId: "id" } } : null });
beforeEach(() => { vi.resetAllMocks(); api.ttsStatus.mockResolvedValue(status()); api.ttsStop.mockResolvedValue(undefined); api.onSpeechEvent.mockImplementation(async (callback) => { event = callback; return vi.fn(); }); });
afterEach(() => { cleanup(); vi.useRealTimers(); });
it("subscribes before the metadata read and never synthesizes", async () => {
  const trace: string[] = []; api.onSpeechEvent.mockImplementation(async callback => { event = callback; trace.push("subscribe"); return vi.fn(); }); api.ttsStatus.mockImplementation(async () => { trace.push("status"); return status(); });
  renderHook(usePetSpeech); await waitFor(() => expect(trace).toEqual(["subscribe", "status"]));
});
it("terminal and old events cannot clear newer speech", async () => {
  const { result } = renderHook(usePetSpeech); await waitFor(() => expect(api.ttsStatus).toHaveBeenCalled());
  act(() => event({ generation: 1, state: "preparing" })); expect(result.current.phase).toBe("preparing");
  act(() => event({ generation: 1, state: "finished" })); expect(result.current.phase).toBe("idle");
  act(() => event({ generation: 2, state: "speaking" })); act(() => event({ generation: 1, state: "error", message: "old" })); expect(result.current.phase).toBe("speaking"); expect(result.current.error).toBeNull();
});
it("lost terminal events recover through metadata only", async () => {
  vi.useFakeTimers(); const { result } = renderHook(usePetSpeech); await act(async () => { });
  act(() => event({ generation: 1, state: "speaking" })); await act(async () => { await vi.advanceTimersByTimeAsync(750); }); expect(result.current.phase).toBe("idle");
});
it("same-generation late status cannot resurrect finished speech", async () => {
  let resolve!: (v: any) => void; api.ttsStatus.mockReturnValue(new Promise(r => { resolve = r; })); const { result } = renderHook(usePetSpeech); await act(async () => { });
  act(() => event({ generation: 4, state: "speaking" })); act(() => event({ generation: 4, state: "finished" })); await act(async () => { resolve(status(4)); }); expect(result.current.phase).toBe("idle");
});
it.each(["error", "cancelled", "finished"])("%s clears active speech controls", async (state) => {
  const { result } = renderHook(usePetSpeech); await waitFor(() => expect(api.ttsStatus).toHaveBeenCalled()); act(() => event({ generation: 1, state: "preparing" })); act(() => event({ generation: 1, state, code: "device" })); expect(result.current.phase).toBe("idle");
  act(() => event({ generation: 2, state: "speaking" })); expect(result.current.phase).toBe("speaking"); expect(result.current.error).toBeNull();
});
it("stop leaves text alone and terminal controls reusable", async () => {
  const { result } = renderHook(usePetSpeech); await waitFor(() => expect(api.ttsStatus).toHaveBeenCalled()); act(() => event({ generation: 2, state: "speaking" })); await act(async () => result.current.stop()); expect(api.ttsStop).toHaveBeenCalledTimes(1); expect(result.current.phase).toBe("idle");
});
it("disposes a subscription resolved after unmount", async () => {
  let resolve!: (fn: () => void) => void; const unlisten = vi.fn(); api.onSpeechEvent.mockReturnValue(new Promise(r => { resolve = r; })); const { unmount } = renderHook(usePetSpeech); unmount(); await act(async () => resolve(unlisten)); expect(unlisten).toHaveBeenCalledTimes(1);
});
