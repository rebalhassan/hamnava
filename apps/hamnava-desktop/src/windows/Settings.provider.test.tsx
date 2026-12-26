// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ProviderSection } from "./settings/ProviderSection";
import type { AppConfig } from "../types/core";
import { customApiPreset, defaultCustomApi } from "../types/customApi";

const ipc = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

afterEach(cleanup);
beforeEach(() => {
  ipc.invoke.mockReset();
  ipc.invoke.mockImplementation(async (command: string) => {
    if (command === "model_credentials_available") return true;
    if (command === "fetch_provider_models") return ["gemma3:4b", "qwen3-vl:8b"];
    return undefined;
  });
});

function config(active: AppConfig["provider"]["active"] = "ollama"): AppConfig {
  return {
    provider: {
      active,
      ollama: { endpoint: "http://127.0.0.1:11434", model: "old-model" },
      anthropic: { model: "claude-old", effort: "low", disclosure_acknowledged: false },
      openai_compat: {
        base_url: "https://openrouter.ai/api/v1",
        model: "old-model",
        disclosure_acknowledged: false,
      },
      custom_api: defaultCustomApi(),
    },
  } as AppConfig;
}

function renderProvider(
  current: AppConfig,
  onProvider = vi.fn(),
  apiKey = "",
  onApiKey = vi.fn(),
) {
  return render(
    <ProviderSection
      config={current}
      needsKey={current.provider.active !== "ollama"}
      apiKey={apiKey}
      onApiKey={onApiKey}
      onProvider={onProvider}
    />,
  );
}

it("uses fetched Ollama models and wires the selected ID back into provider settings", async () => {
  const current = config();
  const onProvider = vi.fn();
  renderProvider(current, onProvider);

  const select = screen.getByLabelText("Model") as HTMLSelectElement;
  expect(select.disabled).toBe(true);
  await waitFor(() =>
    expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false),
  );
  expect(ipc.invoke).toHaveBeenCalledWith("model_credentials_available", {
    provider: "ollama",
    endpoint: "http://127.0.0.1:11434",
  });

  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  expect(await screen.findByRole("option", { name: "qwen3-vl:8b" })).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "qwen3-vl:8b" } });
  await waitFor(() =>
    expect(onProvider).toHaveBeenCalledWith({
      ollama: { endpoint: "http://127.0.0.1:11434", model: "qwen3-vl:8b" },
    }),
  );
  expect(ipc.invoke).toHaveBeenCalledWith("fetch_provider_models", {
    provider: "ollama",
    endpoint: "http://127.0.0.1:11434",
  });
  expect(ipc.invoke).toHaveBeenCalledWith("probe_provider_model_vision", {
    provider: "ollama",
    endpoint: "http://127.0.0.1:11434",
    model: "qwen3-vl:8b",
  });
});

it("clears a typed key when the OpenAI-compatible base URL changes", () => {
  const current = config("open_ai_compat");
  const onApiKey = vi.fn();
  renderProvider(current, vi.fn(), "typed-private-key", onApiKey);

  fireEvent.change(screen.getByLabelText("Base URL"), {
    target: { value: "https://api.new-provider.example/v1" },
  });

  expect(onApiKey).toHaveBeenCalledWith("");
});

it("clears a typed key when selecting the OpenRouter preset changes the endpoint", () => {
  const current = config("open_ai_compat");
  current.provider.openai_compat.base_url = "https://api.old-provider.example/v1";
  const onApiKey = vi.fn();
  renderProvider(current, vi.fn(), "typed-private-key", onApiKey);

  fireEvent.click(screen.getByRole("button", { name: "OpenRouter" }));

  expect(onApiKey).toHaveBeenCalledWith("");
});

it("the OpenAI preset points at OpenAI and drops a model from another service", () => {
  const current = config("open_ai_compat");
  current.provider.openai_compat.base_url = "https://openrouter.ai/api/v1";
  current.provider.openai_compat.model = "openai/gpt-4o-mini";
  const onProvider = vi.fn();
  renderProvider(current, onProvider, "", vi.fn());

  fireEvent.click(screen.getByRole("button", { name: "OpenAI" }));

  expect(onProvider).toHaveBeenCalledWith({
    openai_compat: expect.objectContaining({ base_url: "https://api.openai.com/v1", model: "" }),
  });
});

it("offers fast mode only on OpenAI and saves the choice", () => {
  const current = config("open_ai_compat");
  current.provider.openai_compat.base_url = "https://openrouter.ai/api/v1";
  const onProvider = vi.fn();
  renderProvider(current, onProvider, "", vi.fn());
  expect(screen.queryByLabelText("Fast mode")).toBeNull();

  cleanup();
  current.provider.openai_compat.base_url = "https://api.openai.com/v1";
  renderProvider(current, onProvider, "", vi.fn());
  fireEvent.click(screen.getByLabelText("Fast mode"));

  expect(onProvider).toHaveBeenCalledWith({
    openai_compat: expect.objectContaining({ base_url: "https://api.openai.com/v1", fast: true }),
  });
});

it("links to the chosen provider's key page through the allowlisted command", () => {
  renderProvider(config("anthropic"), vi.fn(), "", vi.fn());

  fireEvent.click(screen.getByRole("button", { name: /Get an Anthropic key/ }));

  expect(ipc.invoke).toHaveBeenCalledWith("open_help_link", { link: "anthropic_keys" });
});

it("keeps the model out of config while image support verification is pending", async () => {
  const current = config();
  const onProvider = vi.fn();
  const pending = deferred<void>();
  ipc.invoke.mockImplementation(async (command: string) => {
    if (command === "model_credentials_available") return true;
    if (command === "fetch_provider_models") return ["gemma3:4b"];
    if (command === "probe_provider_model_vision") return pending.promise;
    return undefined;
  });
  renderProvider(current, onProvider);
  await waitFor(() =>
    expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false),
  );
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "gemma3:4b" } });

  expect(screen.getByRole("status").textContent).toMatch(/checking/i);
  expect(onProvider).not.toHaveBeenCalled();
  await waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith(
    "probe_provider_model_vision",
    expect.objectContaining({ model: "gemma3:4b" }),
  ));
  pending.resolve(undefined);
  await waitFor(() => expect(onProvider).toHaveBeenCalledWith({
    ollama: { endpoint: "http://127.0.0.1:11434", model: "gemma3:4b" },
  }));
});

it("does not commit image-unsupported or unverified provider models", async () => {
  const current = config();
  const onProvider = vi.fn();
  ipc.invoke.mockImplementation(async (command: string) => {
    if (command === "model_credentials_available") return true;
    if (command === "fetch_provider_models") return ["text-model"];
    if (command === "probe_provider_model_vision")
      throw new Error("This model does not support image input.");
    return undefined;
  });
  renderProvider(current, onProvider);
  await waitFor(() =>
    expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false),
  );
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "text-model" });
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "text-model" } });

  expect((await screen.findByRole("alert")).textContent).toMatch(/does not support image input/i);
  expect(onProvider).not.toHaveBeenCalled();
});

it("uses a typed cloud key for readiness without requiring a keychain credential", async () => {
  const current = config("anthropic");
  ipc.invoke.mockImplementation(async (command: string, args?: { apiKey?: string }) => {
    if (command === "model_credentials_available") return args?.apiKey === "typed-only-key";
    return undefined;
  });
  renderProvider(current, vi.fn(), "typed-only-key");

  await waitFor(() =>
    expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false),
  );
  expect(ipc.invoke).toHaveBeenCalledWith("model_credentials_available", {
    provider: "anthropic",
    endpoint: "",
    apiKey: "typed-only-key",
  });
});

it("keeps arbitrary Custom API model selection manual", () => {
  const current = config("custom_api");
  current.provider.custom_api = {
    ...defaultCustomApi(),
    endpoint: "https://custom.example/v1/chat/completions",
    model: "manually-entered-model",
  };
  renderProvider(current);

  expect((screen.getByLabelText("Model") as HTMLInputElement).tagName).toBe("INPUT");
  expect(screen.queryByRole("button", { name: "Fetch models" })).toBeNull();
});

it.each(["gemini", "zai"] as const)("offers model discovery for the built-in %s preset", async (preset) => {
  const current = config("custom_api");
  current.provider.custom_api = customApiPreset(preset);
  renderProvider(current);

  await waitFor(() => expect(screen.getByRole("button", { name: "Fetch models" })).toBeTruthy());
  expect((screen.getByLabelText("Model") as HTMLSelectElement).tagName).toBe("SELECT");
});

it("sets how hard an Anthropic model thinks", () => {
  const onProvider = vi.fn();
  renderProvider(config("anthropic"), onProvider);

  const levels = within(screen.getByRole("radiogroup", { name: "Thinking" }));
  expect(levels.getAllByRole("radio")).toHaveLength(5);
  expect((levels.getByLabelText("Low") as HTMLInputElement).checked).toBe(true);
  fireEvent.click(levels.getByLabelText("Extra"));
  expect(onProvider).toHaveBeenCalledWith({
    anthropic: { model: "claude-old", effort: "x_high", disclosure_acknowledged: false },
  });
});

it("leaves OpenAI-compatible thinking on Auto until a level is chosen", () => {
  const current = config("open_ai_compat");
  const onProvider = vi.fn();
  const { unmount } = renderProvider(current, onProvider);
  expect((screen.getByLabelText("Auto") as HTMLInputElement).checked).toBe(true);
  fireEvent.click(screen.getByLabelText("Off"));
  expect(onProvider).toHaveBeenCalledWith({ openai_compat: { ...current.provider.openai_compat, effort: "off" } });

  unmount();
  current.provider.openai_compat.effort = "high";
  renderProvider(current, onProvider);
  fireEvent.click(screen.getByLabelText("Auto"));
  expect(onProvider).toHaveBeenLastCalledWith({ openai_compat: { ...current.provider.openai_compat, effort: null } });
});

it("offers no thinking control where support is unknown", () => {
  for (const active of ["ollama", "custom_api"] as const) {
    renderProvider(config(active));
    expect(screen.queryByRole("radiogroup", { name: "Thinking" })).toBeNull();
    cleanup();
  }
});
