// @vitest-environment jsdom
import { act, renderHook, waitFor, cleanup } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { usePetVoice, type VoiceOptions } from "./usePetVoice";
const ipc = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: any }) => void>(),
  voiceStart: vi.fn(),
  voiceReject: vi.fn(),
  voiceStop: vi.fn(),
  voiceCancel: vi.fn(),
  voiceStatus: vi.fn(),
  submitPrompt: vi.fn(),
  userComposing: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (name: string, handler: (event: { payload: any }) => void) => {
      ipc.handlers.set(name, handler);
      return () => {
        ipc.handlers.delete(name);
      };
    },
  ),
}));
vi.mock("../bridge/coreCommands", () => ipc);
function options(patch: Partial<VoiceOptions> = {}): VoiceOptions {
  return {
    busy: false,
    draft: "",
    snipping: false,
    disclosure: false,
    onTranscript: vi.fn(),
    onOpen: vi.fn(),
    notify: vi.fn(),
    ...patch,
  };
}
function event(name: string, payload: unknown): void {
  ipc.handlers.get(name)?.({ payload });
}
afterEach(cleanup);
beforeEach(() => {
  vi.resetAllMocks();
  ipc.handlers.clear();
  ipc.voiceStart.mockResolvedValue(1);
  ipc.voiceReject.mockResolvedValue(undefined);
  ipc.voiceStop.mockResolvedValue(undefined);
  ipc.voiceCancel.mockResolvedValue(undefined);
  ipc.voiceStatus.mockResolvedValue({
    holdSupported: true,
    activeSession: null,
    config: {
      enabled: true,
      model: "base_en_q5",
      mode: "hold",
      hotkey: "Ctrl+Alt+Space",
    },
    base: { installed: true },
    small: { installed: false },
  });
});

it("hands a transcript and its confidence to onTranscript", async () => {
  const opts = options();
  const { result } = renderHook(() => usePetVoice(opts));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  act(() =>
    event("voice-event", {
      sessionId: 1,
      kind: "transcript",
      text: "review me",
      confidence: 0.8,
    }),
  );
  expect(result.current.phase).toBe("heard");
  expect(opts.onTranscript).toHaveBeenCalledWith("review me", 0.8);
  expect(ipc.submitPrompt).not.toHaveBeenCalled();
});

it("tells the core the user is composing from capture until the draft is cleared", async () => {
  const opts = options();
  const { result } = renderHook(() => usePetVoice(opts));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  expect(ipc.userComposing).not.toHaveBeenCalled();
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  act(() =>
    event("voice-event", {
      sessionId: 1,
      kind: "transcript",
      text: "review me",
      confidence: 0.3,
    }),
  );
  expect(ipc.userComposing).toHaveBeenLastCalledWith(true);
  act(() => result.current.reset());
  expect(ipc.userComposing).toHaveBeenLastCalledWith(false);
});

it.each([
  { draft: "typed work" },
  { busy: true },
  { disclosure: true },
  { snipping: true },
])("refuses capture over protected work %j", async (patch) => {
  const opts = options(patch);
  const { result } = renderHook(() => usePetVoice(opts));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  expect(ipc.voiceStart).not.toHaveBeenCalled();
  expect(ipc.voiceReject).toHaveBeenCalledWith(1);
  expect(result.current.hint).toBeTruthy();
  expect(opts.onTranscript).not.toHaveBeenCalled();
  expect(opts.onOpen).not.toHaveBeenCalled();
  expect(opts.notify).not.toHaveBeenCalled();
});

it("starts the microphone without waiting for the panel reveal", async () => {
  const { result } = renderHook(() => usePetVoice(options()));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  ipc.voiceStatus.mockReturnValue(new Promise(() => undefined));
  act(() => {
    event("voice-start-request", { requestId: 1 });
  });
  expect(ipc.voiceStatus).toHaveBeenLastCalledWith(true);
  expect(ipc.voiceStart).toHaveBeenCalledWith(1);
  await waitFor(() => expect(result.current.pending).toBe(false));
  expect(result.current.phase).toBe("recording");
});

it("ignores late results after cancellation", async () => {
  const opts = options();
  const { result } = renderHook(() => usePetVoice(opts));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  await act(async () => {
    await result.current.cancel();
  });
  act(() =>
    event("voice-event", {
      sessionId: 1,
      kind: "transcript",
      text: "stale",
      confidence: 0.9,
    }),
  );
  expect(opts.onTranscript).not.toHaveBeenCalled();
  expect(result.current.phase).toBe("idle");
});

it("accepts recording events emitted before the start promise resolves", async () => {
  let resolve!: (id: number) => void;
  ipc.voiceStart.mockReturnValue(
    new Promise((r) => {
      resolve = r;
    }),
  );
  const { result } = renderHook(() => usePetVoice(options()));
  await waitFor(() =>
    expect(ipc.handlers.has("voice-start-request")).toBe(true),
  );
  act(() => {
    event("voice-start-request", { requestId: 1 });
    event("voice-event", {
      sessionId: 1,
      kind: "recording",
      elapsedMs: 34,
      level: 0.5,
    });
  });
  expect(result.current.phase).toBe("recording");
  expect(result.current.level).toBe(0.5);
  await act(async () => {
    resolve(1);
  });
});
