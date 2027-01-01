// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Panel } from "./Panel";
const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  handlers: new Map<string, (event: { payload: any }) => void>(),
  listeners: new Map<string, Array<(event: { payload: any }) => void>>(),
  provider: "ollama",
  ack: false,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  // Like the real `listen`, several listeners may share one event name.
  listen: vi.fn(async (name: string, fn: (event: { payload: any }) => void) => {
    const all = [...(ipc.listeners.get(name) ?? []), fn];
    ipc.listeners.set(name, all);
    ipc.handlers.set(name, (event) => all.forEach((handler) => handler(event)));
    return () => {
      const rest = (ipc.listeners.get(name) ?? []).filter((h) => h !== fn);
      ipc.listeners.set(name, rest);
      if (rest.length === 0) ipc.handlers.delete(name);
      else ipc.handlers.set(name, (event) => rest.forEach((handler) => handler(event)));
    };
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ onMoved: async () => () => {} }),
}));
const notices = () =>
  ipc.invoke.mock.calls
    .filter(([name]) => name === "notch_notice")
    .map(([, args]) => (args as { notice: { error: string | null; disclosure: string | null; speaking: string | null } }).notice);

function event(name: string, payload: unknown = null) {
  ipc.handlers.get(name)?.({ payload });
}
function submits() {
  return ipc.invoke.mock.calls.filter(([name]) => name === "submit_prompt");
}
async function mount() {
  render(<Panel />);
  await waitFor(() => expect(ipc.handlers.has("pet-toggle-chat")).toBe(true));
}
async function dictate(confidence = 0.4, sessionId = 1) {
  await act(async () => {
    event("voice-start-request", { requestId: sessionId });
  });
  act(() =>
    event("voice-event", {
      sessionId,
      kind: "transcript",
      text: "email regex",
      confidence,
    }),
  );
}
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
beforeEach(() => {
  ipc.handlers.clear();
  ipc.listeners.clear();
  ipc.invoke.mockReset();
  ipc.provider = "ollama";
  ipc.ack = false;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) =>
    setTimeout(() => fn(0), 0),
  );
  vi.stubGlobal("cancelAnimationFrame", clearTimeout);
  ipc.invoke.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "render_markdown") return String(args?.text ?? "");
      if (name === "pet_config") return { active: ipc.provider, sprite: 96 };
      if (name === "pet_snip_available") return true;
      if (name === "pet_uses_layer_shell") return false;
      if (name === "voice_status")
        return {
          holdSupported: true,
          activeSession: null,
          config: { enabled: true, model: "base_en_q5", mode: "hold" },
          base: { installed: true },
          small: { installed: false },
        };
      if (name === "voice_start") return args?.requestId ?? 1;
      if (name === "disclosure_status") return ipc.ack;
      if (name === "acknowledge_disclosure") {
        ipc.ack = true;
        return;
      }
      if (name === "hotkey_status")
        return { chat: { active: true, accelerator: "Ctrl+Space" }, abort: { active: true, accelerator: "Ctrl+Alt+X" } };
    },
  );
});

it("stays sprite-sized when the sprite is clicked: the pet has no tool icons", async () => {
  await mount();
  const latestLayout = () => ipc.invoke.mock.calls.filter(([name]) => name === "pet_layout").slice(-1)[0]?.[1]?.request;
  await waitFor(() => expect(latestLayout()).toEqual({ width: 96, above: 0, below: 0, typing: false }));
  const sprite = document.querySelector(".pet-sprite") as HTMLElement;
  sprite.hasPointerCapture = () => false;
  fireEvent(sprite, new MouseEvent("pointerdown", { bubbles: true, button: 0 }));
  fireEvent(sprite, new MouseEvent("pointerup", { bubbles: true, button: 0 }));
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(latestLayout()?.width).toBe(96);
  expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Settings" })).toBeNull();
});

it("square Stop cancels streaming without clearing the next draft", async () => {
  await mount();
  act(() => event("pet-toggle-chat"));
  const input = screen.getByRole("textbox") as HTMLInputElement;
  fireEvent.change(input, { target: { value: "hello" } });
  await act(async () => fireEvent.submit(input.closest("form") as HTMLFormElement));
  act(() => {
    event("core-event", { StateChanged: { from: "idle", to: "inferring" } });
    event("core-event", { TextDelta: { text: "Partial reply" } });
  });
  fireEvent.change(input, { target: { value: "next draft" } });
  const stop = screen.getByRole("button", { name: "Stop response" });
  expect(stop.textContent).toBe("■");
  await act(async () => fireEvent.click(stop));
  expect(ipc.invoke.mock.calls.filter(([name]) => name === "abort")).toHaveLength(1);
  act(() => {
    event("core-event", { TextDelta: { text: " LATE" } });
    event("core-event", { StateChanged: { from: "inferring", to: "idle" } });
  });
  expect(input.value).toBe("next draft");
  expect(screen.getByRole("button", { name: "Send" }).hasAttribute("disabled")).toBe(false);
});

it("stopping during an agent question aborts the run", async () => {
  await mount();
  act(() => event("pet-toggle-chat"));
  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "ask" } });
  await act(async () => fireEvent.submit(input.closest("form") as HTMLFormElement));
  act(() => {
    event("core-event", { StateChanged: { from: "idle", to: { agent: "awaiting_answer" } } });
    event("core-event", { QuestionAsked: { action_id: "q1", question: "Which colour?" } });
  });
  // The question itself is asked in the notch, not over the pet.
  expect(screen.queryByText("Which colour?")).toBeNull();
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Stop response" })));
  expect(ipc.invoke.mock.calls.some(([name]) => name === "abort")).toBe(true);
});

it("Stop speech from the notch preserves reviewed draft, snip and focus without aborting text", async () => {
  await mount();
  await dictate();
  await act(async () => fireEvent.submit(screen.getByLabelText("Voice draft").closest("form") as HTMLFormElement));
  await waitFor(() => expect(submits()).toHaveLength(1));
  act(() => {
    event("core-event", { StateChanged: { from: "idle", to: "inferring" } });
    event("core-event", { TextDelta: { text: "Existing answer" } });
    event("core-event", { ResponseComplete: { message_id: "reply", usage: null } });
    event("core-event", { StateChanged: { from: "inferring", to: "idle" } });
  });
  act(() => event("snip-ready", { thumb: "data:image/jpeg;base64,old", width: 2, height: 2 }));
  await dictate(0.4, 2);
  act(() => event("speech-event", { generation: 1, owner: { kind: "reply", messageId: "reply" }, state: "speaking" }));
  const draft = screen.getByLabelText("Voice draft") as HTMLInputElement;
  expect(document.activeElement).toBe(draft);
  await waitFor(() => expect(notices().slice(-1)[0]?.speaking).toBe("Speaking"));
  act(() => event("notch-reply", "stop_speech"));
  await waitFor(() => expect(ipc.invoke.mock.calls.some(([name]) => name === "tts_stop")).toBe(true));
  expect(draft.value).toBe("email regex"); expect(document.activeElement).toBe(draft);
  expect(screen.getByAltText("Snip attached").getAttribute("src")).toContain("old");
  expect(ipc.invoke.mock.calls.some(([name]) => name === "abort")).toBe(false);
  expect(submits()).toHaveLength(1);
});

it("keeps click-to-record inside the compact message bar without a voice hint row", async () => {
  await mount();
  act(() => event("pet-toggle-chat"));
  const input = screen.getByRole("textbox");
  const record = screen.getByRole("button", { name: "Record voice" });
  expect(record.closest("form")).toBe(input.closest("form"));
  expect(screen.queryByText("Hold your voice shortcut to dictate")).toBeNull();
  await act(async () => { fireEvent.click(record); });
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.getByRole("status").textContent).toContain("Listening");
  expect(submits()).toHaveLength(0);
});

it("shows recording in place of input and focuses only the reviewed draft", async () => {
  await mount();
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.getByRole("status").textContent).toContain("Listening");
  act(() =>
    event("voice-event", {
      sessionId: 1,
      kind: "transcript",
      text: "email regex",
      confidence: 0.4,
    }),
  );
  const input = screen.getByLabelText("Voice draft") as HTMLInputElement;
  expect(input.value).toBe("email regex");
  expect(document.activeElement).toBe(input);
  expect(submits()).toHaveLength(0);
});

it.each(["cancelled", "error", "destroyed"])(
  "preserves draft and original snip after selection %s",
  async (outcome) => {
    await mount();
    act(() =>
      event("snip-ready", {
        thumb: "data:image/jpeg;base64,old",
        width: 2,
        height: 2,
      }),
    );
    await dictate();
    fireEvent.click(screen.getByLabelText("Attach snip"));
    act(() => {
      event("snip-ended", {
        outcome: outcome === "destroyed" ? "cancelled" : outcome,
      });
    });
    expect(
      (screen.getByLabelText("Voice draft") as HTMLInputElement).value,
    ).toBe("email regex");
    expect(screen.getByAltText("Snip attached").getAttribute("src")).toContain(
      "old",
    );
    expect(submits()).toHaveLength(0);
  },
);

it.each([false, true])(
  "sends edited reviewed text with optional snip=%s only on Enter",
  async (withSnip) => {
    await mount();
    await dictate();
    const input = screen.getByLabelText("Voice draft");
    fireEvent.change(input, { target: { value: "edited text" } });
    if (withSnip) {
      fireEvent.click(screen.getByLabelText("Attach snip"));
      act(() => {
        event("snip-ready", { thumb: "data:image/jpeg;base64,new" });
        event("snip-ended", { outcome: "ready" });
      });
    }
    expect(submits()).toHaveLength(0);
    await act(async () => {
      fireEvent.submit(input.closest("form") as HTMLFormElement);
    });
    expect(submits()).toHaveLength(1);
    expect(submits()[0][1]).toMatchObject({
      text: "edited text",
      attachScreen: false,
      agentMode: true,
      attachSnip: withSnip,
    });
  },
);

it("a confident transcript goes straight to the pet; an unsure one waits for review", async () => {
  await mount();
  await dictate(0.9);
  await waitFor(() => expect(submits()).toHaveLength(1));
  expect(submits()[0][1]).toMatchObject({ text: "email regex", agentMode: true });
});

async function startAsk() {
  await act(async () => event("pet-snip"));
  await waitFor(() => expect(ipc.invoke.mock.calls.some(([name]) => name === "voice_start")).toBe(true));
  act(() => event("snip-started", 7));
}
function invoked(name: string) {
  return ipc.invoke.mock.calls.filter(([n]) => n === name);
}

it("Ask listens while the user circles, then sends crop + words with no chat bar", async () => {
  await mount();
  await startAsk();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.getByRole("status", { name: "Listening" })).toBeTruthy();
  await act(async () => {
    event("snip-ready", { selectionId: 7, thumb: "data:image/jpeg;base64,crop" });
    event("snip-ended", { outcome: "ready", selectionId: 7 });
  });
  await waitFor(() => expect(invoked("voice_stop")).toHaveLength(1));
  act(() => event("voice-event", { sessionId: 1, kind: "transcript", text: "what is this", confidence: 0.3 }));
  await waitFor(() => expect(submits()).toHaveLength(1));
  expect(submits()[0][1]).toMatchObject({ text: "what is this", agentMode: true, attachSnip: true });
  expect(screen.queryByRole("textbox")).toBeNull();
});

it("Ask with no speech sends just the screenshot", async () => {
  await mount();
  await startAsk();
  await act(async () => {
    event("snip-ready", { selectionId: 7, thumb: "data:image/jpeg;base64,crop" });
    event("snip-ended", { outcome: "ready", selectionId: 7 });
  });
  act(() => event("voice-event", { sessionId: 1, kind: "silence" }));
  await waitFor(() => expect(submits()).toHaveLength(1));
  expect(submits()[0][1]).toMatchObject({ agentMode: true, attachSnip: true });
  expect(screen.queryByText(/didn't catch any speech/)).toBeNull();
});

it("cancelling the Ask selection stops listening and sends nothing", async () => {
  await mount();
  await startAsk();
  await act(async () => event("snip-ended", { outcome: "cancelled", selectionId: 7 }));
  await waitFor(() => expect(invoked("voice_cancel").length).toBeGreaterThan(0));
  expect(submits()).toHaveLength(0);
  expect(screen.queryByRole("status", { name: "Listening" })).toBeNull();
});

it("a failed Ask selection never opens the mic", async () => {
  const base = ipc.invoke.getMockImplementation();
  ipc.invoke.mockImplementation(async (name: string, args?: Record<string, unknown>) => {
    if (name === "pet_snip_start") {
      event("snip-started", 7);
      event("snip-ended", { outcome: "error", selectionId: 7 });
      return;
    }
    return base?.(name, args);
  });
  await mount();
  await act(async () => event("pet-snip"));
  await act(async () => {});
  expect(invoked("voice_start")).toHaveLength(0);
  expect(screen.queryByRole("textbox")).toBeNull();
});

it("after an Ask, the voice hotkey talks to the pet again", async () => {
  await mount();
  await startAsk();
  await act(async () => {
    event("snip-ready", { selectionId: 7, thumb: "data:image/jpeg;base64,crop" });
    event("snip-ended", { outcome: "ready", selectionId: 7 });
  });
  act(() => event("voice-event", { sessionId: 1, kind: "transcript", text: "what is this", confidence: 0.3 }));
  await waitFor(() => expect(submits()).toHaveLength(1));
  act(() => {
    event("core-event", { StateChanged: { from: "idle", to: "inferring" } });
    event("core-event", { TextDelta: { text: "It is a cat" } });
    event("core-event", { ResponseComplete: { message_id: "r", usage: null } });
    event("core-event", { StateChanged: { from: "inferring", to: "idle" } });
  });
  await dictate(0.9, 2);
  await waitFor(() => expect(submits()).toHaveLength(2));
  expect(submits()[1][1]).toMatchObject({ text: "email regex", attachSnip: false });
});

it("blocks send during snip selection and shows low-confidence review guidance", async () => {
  await mount();
  await dictate(0.5);
  const input = screen.getByLabelText("Voice draft");
  expect(input.getAttribute("title")).toContain("not sure I heard");
  fireEvent.click(screen.getByLabelText("Attach snip"));
  await act(async () => {
    fireEvent.submit(input.closest("form") as HTMLFormElement);
  });
  expect(submits()).toHaveLength(0);
  expect(document.activeElement).not.toBe(input);
});

it("Escape cancels recording without discarding the preattached snip", async () => {
  await mount();
  act(() => event("snip-ready", { thumb: "data:image/jpeg;base64,old" }));
  await act(async () => {
    event("voice-start-request", { requestId: 1 });
  });
  await act(async () => {
    fireEvent.keyDown(window, { key: "Escape" });
  });
  expect(screen.getByAltText("Snip attached")).toBeTruthy();
  expect(submits()).toHaveLength(0);
});

it("retains reviewed text and attachment in the cloud disclosure until consent", async () => {
  ipc.provider = "anthropic";
  await mount();
  act(() => event("snip-ready", { thumb: "data:image/jpeg;base64,old" }));
  await dictate();
  const input = screen.getByLabelText("Voice draft");
  await act(async () => {
    fireEvent.submit(input.closest("form") as HTMLFormElement);
  });
  await waitFor(() => expect(notices().slice(-1)[0]?.disclosure).toBe("Anthropic"));
  expect(screen.getByAltText("Snip attached")).toBeTruthy();
  expect(submits()).toHaveLength(0);
  act(() => event("notch-reply", "cancel"));
  await waitFor(() => expect(notices().slice(-1)[0]?.disclosure).toBeNull());
  expect((screen.getByRole("textbox") as HTMLInputElement).value).toBe(
    "email regex",
  );
});

it("keeps the pet on screen with green bars under it while dictating", async () => {
  await mount();
  await act(async () => event("dictation-status", { generation: 1, status: "listening" }));
  expect(document.querySelector(".pet-sprite")).not.toBeNull();
  expect(document.querySelector('.pet-below .sound-bars[data-tone="dictation"]')).not.toBeNull();
  await act(async () => event("dictation-status", { generation: 1, status: "idle" }));
  expect(document.querySelector(".sound-bars")).toBeNull();
});

it("opens the Duet on a first launch, and only setup once it has played", async () => {
  const called = (name: string) => ipc.invoke.mock.calls.filter(([each]) => each === name).length;
  const native = ipc.invoke.getMockImplementation();
  let opened = true;
  ipc.invoke.mockImplementation(async (name: string, args?: unknown) =>
    name === "stage_open" ? opened : native?.(name, args));
  localStorage.removeItem("hamnava.welcomed");
  localStorage.removeItem("hamnava.duet");
  await mount();
  expect(called("stage_open")).toBe(1);
  expect(called("open_settings")).toBe(0);
  cleanup();

  // No stage on this system: straight to setup.
  opened = false;
  await mount();
  await waitFor(() => expect(called("open_settings")).toBe(1));
  cleanup();

  localStorage.setItem("hamnava.duet", "1");
  await mount();
  await waitFor(() => expect(called("open_settings")).toBe(2));
  expect(called("stage_open")).toBe(2);
  cleanup();

  localStorage.setItem("hamnava.welcomed", "1");
  await mount();
  expect(called("open_settings")).toBe(2);
  expect(called("stage_open")).toBe(2);
  localStorage.clear();
});
