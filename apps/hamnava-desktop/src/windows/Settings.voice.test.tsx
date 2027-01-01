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
import { Settings } from "./Settings";
// jsdom has no matchMedia; the sonner toaster reads it on mount.
Object.defineProperty(window, "matchMedia", {
  writable: true,
  value: (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    addListener: () => undefined,
    removeListener: () => undefined,
    dispatchEvent: () => false,
    onchange: null,
  }),
});

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(),
  handlers: new Map<string, (event: { payload: any }) => void>(),
  hold: true,
  downloading: false,
  installed: false,
  error: null as string | null,
  nano: null as Record<string, unknown> | null,
  inUse: null as string | null,
  askFirst: false,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, fn: (event: { payload: any }) => void) => {
    ipc.handlers.set(name, fn);
    return () => {
      if (ipc.handlers.get(name) === fn) ipc.handlers.delete(name);
    };
  }),
}));
const fixture = () => ({
  provider: {
    active: "ollama",
    ollama: { endpoint: "http://localhost:11434", model: "test" },
    anthropic: { model: "test", disclosure_acknowledged: false },
    openai_compat: {
      base_url: "https://openrouter.ai/api/v1",
      model: "test",
      disclosure_acknowledged: false,
    },
  },
  panel: {
    hotkey: "Control+Space",
    snip_hotkey: "Control+Shift+Space",
    abort_hotkey: "Ctrl+Alt+X",
    anchor: "bottom-right",
    width: 96,
    height: 96,
    x: null,
    y: null,
  },
  voice: {
    enabled: true,
    hotkey: "Ctrl+Alt+Space",
    mode: "hold",
    model: "base_en_q5",
  },
});
let config = fixture();
function calls(command: string) {
  return ipc.invoke.mock.calls.filter(([name]) => name === command);
}
async function mount(section?: string) {
  render(<Settings />);
  await waitFor(() =>
    expect(
      (screen.getByRole("button", { name: "Save changes" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false),
  );
  if (section) await openTab(section);
}
async function openTab(section: string) {
  await act(async () => {
    // Radix tabs activate on mouse down, not click.
    fireEvent.mouseDown(screen.getByRole("tab", { name: section }), {
      button: 0,
      ctrlKey: false,
    });
  });
}
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.location.hash = "";
});
beforeEach(() => {
  ipc.invoke.mockReset();
  ipc.handlers.clear();
  ipc.hold = true;
  ipc.downloading = false;
  ipc.installed = false;
  ipc.error = null;
  ipc.nano = null;
  ipc.inUse = null;
  ipc.askFirst = false;
  localStorage.clear();
  config = fixture();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    configurable: true,
    value: vi.fn(),
  });
  ipc.invoke.mockImplementation(
    async (name: string, args?: Record<string, any>) => {
      if (name === "config_get") return config;
      if (name === "hotkey_status")
        return {
          chat: { active: true },
          snip: { active: true },
          abort: { active: false, error: "Stop shortcut is taken. Pick another." },
          voice: {
            active: ipc.hold,
            error: ipc.hold ? null : "Physical release isn't available",
          },
        };
      if (name === "voice_status")
        return {
          holdSupported: ipc.hold,
          activeSession: null,
          config: config.voice,
          base: {
            installed: ipc.installed,
            downloading: ipc.downloading,
            progress: 0,
            error: ipc.error,
          },
          small: {
            installed: false,
            downloading: false,
            progress: 0,
            error: null,
          },
          nano: ipc.nano,
          inUse: ipc.inUse,
          askFirst: ipc.askFirst,
        };
      if (name === "dictation_language") return "en";
      if (name === "voice_setup_decline") ipc.askFirst = false;
      if (name === "voice_model_download") {
        ipc.downloading = true;
        ipc.error = null;
      }
      if (name === "voice_model_download_cancel") {
        ipc.downloading = false;
        ipc.error = "Download cancelled. You can retry.";
      }
      if (name === "config_set") config = args?.config;
    },
  );
});
it("shows the global stop shortcut, reports registration failure and saves a new binding", async () => {
  await mount("Pet");
  expect(screen.getByText("Stop/abort hotkey")).toBeTruthy();
  expect(screen.getByText(/Stop shortcut is taken/)).toBeTruthy();
  const recorder = screen.getByRole("button", { name: "Ctrl+Alt+X" });
  fireEvent.click(recorder);
  fireEvent.keyDown(recorder, { key: "z", code: "KeyZ", ctrlKey: true, altKey: true });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save changes" })); });
  expect(calls("config_set")[0][1].config.panel.abort_hotkey).toBe("Ctrl+Alt+Z");
});

it("stop shortcut conflicts with chat or enabled voice cannot save", async () => {
  config.panel.abort_hotkey = "Control+Space";
  await mount();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save changes" })); });
  expect(calls("config_set")).toHaveLength(0);
  expect(screen.getByText(/different shortcuts/)).toBeTruthy();
});

it("voice_setup_requires_explicit_download", async () => {
  await mount("Voice input");
  expect(
    screen.getByText(
      "Speech is turned into text on this computer. The text, and any screenshot you attach, goes to your model provider when you send it.",
    ),
  ).toBeTruthy();
  expect(screen.queryByText(/Downloads happen only when you click Download/)).toBeNull();
  expect(screen.queryByText(/Silero VAD are required/)).toBeNull();
  expect(calls("voice_model_download")).toHaveLength(0);
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: /^Download \(/ }));
  });
  expect(calls("voice_model_download")[0][1]).toMatchObject({
    model: "base_en_q5",
  });
});
it("unsupported_hold_offers_toggle", async () => {
  ipc.hold = false;
  await mount("Voice input");
  expect(screen.getByText(/release detection is unavailable/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Use toggle mode" }));
  expect(
    (screen.getByLabelText("Recording mode") as HTMLSelectElement).value,
  ).toBe("toggle");
});
it("model_switch_cancels_and_unloads through authoritative config_set", async () => {
  await mount("Voice input");
  fireEvent.change(screen.getByLabelText("Voice model"), {
    target: { value: "small_en_q5" },
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  });
  expect(calls("config_set")[0][1].config.voice.model).toBe("small_en_q5");
  expect(calls("voice_model_download")).toHaveLength(0);
});
it("duplicate_shortcut_cannot_save", async () => {
  config.voice.hotkey = "Ctrl+Space";
  await mount();
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  });
  expect(calls("config_set")).toHaveLength(0);
  expect(screen.getByText(/different shortcuts/)).toBeTruthy();
});
it("supports explicit cancel and retry with progress", async () => {
  await mount("Voice input");
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: /^Download \(/ }));
  });
  act(() =>
    ipc.handlers.get("voice-model-progress")?.({
      payload: { model: "base_en_q5", progress: 0.3, error: null },
    }),
  );
  expect((screen.getByRole("progressbar") as HTMLProgressElement).value).toBe(
    0.3,
  );
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: /Retry download/ }));
  });
  expect(calls("voice_model_download_cancel")).toHaveLength(1);
  expect(calls("voice_model_download")).toHaveLength(2);
});
it("fix_opens_voice_section on first page load as well as an event", async () => {
  window.location.hash = "#voice";
  await mount();
  const heading = screen.getByRole("heading", { name: "Voice" });
  await waitFor(() => expect(document.activeElement).toBe(heading));
  act(() => ipc.handlers.get("settings-section")?.({ payload: "voice" }));
  expect(document.activeElement).toBe(heading);
});

it("the two prompt parts are editable and saved without disturbing other prompt fields", async () => {
  (config as any).prompt = { soul: "Be kind.", part_two: "" };
  await mount("Prompt");
  const soul = screen.getByLabelText("Soul") as HTMLTextAreaElement;
  expect(soul.value).toBe("Be kind.");
  fireEvent.change(soul, { target: { value: "Dry and brief." } });
  fireEvent.change(screen.getByLabelText(/Part 2/), { target: { value: "I use Linux." } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  });
  const saved = calls("config_set")[0][1].config.prompt;
  expect(saved).toEqual({ soul: "Dry and brief.", part_two: "I use Linux." });
});

it("keeps unsaved edits when the Model page opens again and credits change", async () => {
  const native = ipc.invoke.getMockImplementation();
  ipc.invoke.mockImplementation(async (name: string, args?: Record<string, any>) =>
    name === "account_status"
      ? { configured: true, email: null, credits_enabled: false }
      : native?.(name, args),
  );
  await mount();
  const endpoint = (): HTMLInputElement => screen.getByLabelText("Endpoint");
  fireEvent.change(endpoint(), { target: { value: "http://localhost:9999" } });
  const open = async (name: string): Promise<void> => {
    await act(async () => {
      fireEvent.mouseDown(screen.getByRole("tab", { name }), { button: 0, ctrlKey: false });
    });
  };
  await open("Voice input");
  await open("Model");
  expect(endpoint().value).toBe("http://localhost:9999");

  // Credits are saved by their own command; the page still has to notice.
  config = { ...config, provider: { ...config.provider, credits_enabled: true } as typeof config.provider };
  await act(async () => ipc.handlers.get("credits-changed")?.({ payload: null }));
  await screen.findByText(/Starter credits are on/);
  expect(endpoint().value).toBe("http://localhost:9999");
});

const idleModel = { installed: false, downloading: false, progress: 0, error: null };
const press = (name: string | RegExp) =>
  act(async () => { fireEvent.click(screen.getByRole("button", { name })); });

const atVoiceStop = () =>
  localStorage.setItem("hamnava.guide", JSON.stringify({ stop: "voice", finished: [] }));

it("the guide follows the first-launch download and can go on without it", async () => {
  ipc.nano = idleModel;
  atVoiceStop();
  await mount("Voice input");
  await act(async () => ipc.handlers.get("voice-model-progress")?.({
    payload: { model: "cohere_nano", progress: 0.4, error: null },
  }));
  expect(screen.getByText(/The voice model is downloading/)).toBeTruthy();
  await press("Next");
  expect(screen.getByText("I can't answer until I have a model.")).toBeTruthy();
});

it("the guide asks on a metered connection and takes no for an answer", async () => {
  ipc.nano = idleModel;
  atVoiceStop();
  await mount("Voice input");
  ipc.askFirst = true;
  await act(async () => ipc.handlers.get("voice-setup-changed")?.({ payload: null }));
  ipc.askFirst = false;
  await press("Not now");
  expect(calls("voice_setup_decline")).toHaveLength(1);
  expect(screen.getByText(/go on and type to me instead/)).toBeTruthy();
  expect(calls("voice_model_download")).toHaveLength(0);
});

it("the guide downloads the saved model, not the unsaved choice", async () => {
  ipc.nano = idleModel;
  ipc.askFirst = true;
  config.voice.model = "cohere_nano";
  atVoiceStop();
  await mount("Voice input");
  fireEvent.change(modelMenu(), { target: { value: "small_en_q5" } });
  await press("Download now");
  expect(calls("voice_model_download")[0][1]).toEqual({ model: "cohere_nano" });
});

const modelMenu = () => screen.getByLabelText<HTMLSelectElement>("Voice model");
const choices = () => [...modelMenu().options].map((option) => option.text);

it("offers Nano first where it can run", async () => {
  ipc.nano = idleModel;
  await mount("Voice input");
  expect(choices()).toEqual([
    "Transcribe 2 Nano (recommended, 14 languages, 386 MB)",
    "Whisper base (English only, 60 MB)",
    "Whisper small (English only, 190 MB)",
  ]);
});

it("offers only Whisper elsewhere, even with Nano saved", async () => {
  config.voice.model = "cohere_nano";
  await mount("Voice input");
  expect(choices()).toEqual([
    "Whisper base (recommended, English only, 60 MB)",
    "Whisper small (English only, 190 MB)",
  ]);
  expect(modelMenu().value).toBe("base_en_q5");
  await press("Download (60 MB)");
  expect(calls("voice_model_download")[0][1]).toEqual({ model: "base_en_q5" });
});

it("says which model is in use, whatever is chosen but not saved", async () => {
  ipc.nano = { ...idleModel, installed: true };
  ipc.inUse = "cohere_nano";
  config.voice.model = "cohere_nano";
  await mount("Voice input");
  expect(screen.getByText("In use now: Transcribe 2 Nano")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Download/ })).toBeNull();
  fireEvent.change(modelMenu(), { target: { value: "small_en_q5" } });
  expect(screen.getByText("In use now: Transcribe 2 Nano")).toBeTruthy();
  await press("Download (190 MB)");
  expect(calls("voice_model_download")[0][1]).toEqual({ model: "small_en_q5" });
});

it("keeps showing a download of a model other than the chosen one", async () => {
  ipc.nano = { ...idleModel, downloading: true, progress: 0.42 };
  await mount("Voice input");
  expect(modelMenu().value).toBe("base_en_q5");
  expect(screen.getByText("Downloading Transcribe 2 Nano (386 MB).")).toBeTruthy();
  expect(screen.getByText("42%")).toBeTruthy();
  await press("Cancel download");
  expect(calls("voice_model_download_cancel")).toHaveLength(1);
});

it("says when no voice model is installed", async () => {
  await mount("Voice input");
  expect(screen.getByText("No voice model is installed yet.")).toBeTruthy();
});

it("offers a language only for Nano", async () => {
  ipc.nano = idleModel;
  await mount("Voice input");
  expect(screen.queryByLabelText("Language")).toBeNull();
  await act(async () => {
    fireEvent.change(modelMenu(), { target: { value: "cohere_nano" } });
  });
  expect(screen.getByLabelText("Language")).toBeTruthy();
  expect(screen.getByText("Also used by Dictation. Applies right away.")).toBeTruthy();
});

it("shows why a second download can't start", async () => {
  ipc.nano = { ...idleModel, downloading: true };
  await mount("Voice input");
  const native = ipc.invoke.getMockImplementation();
  const message = "Another voice model is downloading. Wait for it to finish or cancel it.";
  ipc.invoke.mockImplementation(async (name: string, args?: Record<string, any>) => {
    if (name === "voice_model_download") throw { code: "busy", message };
    return native?.(name, args);
  });
  await press("Download (60 MB)");
  expect(screen.getByRole("alert").textContent).toBe(message);
});
