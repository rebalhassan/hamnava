// @vitest-environment jsdom
import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApprovalsSection } from "./ApprovalsSection";
import type { AppConfig } from "../../types/core";
import { customApiPreset } from "../../types/customApi";

const ipc = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));

function config(active: AppConfig["provider"]["active"] = "ollama"): AppConfig {
  return {
    approvals: { builtin_auto: [], builtin_ask: [], builtin_never: [] },
    mcp: { servers: [], connectors: [] },
    provider: {
      active,
      ollama: { endpoint: "http://127.0.0.1:11434", model: "main-local" },
      anthropic: { model: "main-claude", effort: "low", disclosure_acknowledged: true },
      openai_compat: { base_url: "https://openrouter.ai/api/v1", model: "main-cloud", disclosure_acknowledged: true },
      custom_api: customApiPreset("gemini"),
    },
  } as unknown as AppConfig;
}

function Harness({ initial }: { initial: AppConfig }) {
  const [current, setCurrent] = useState(initial);
  return <>
    <ApprovalsSection config={current} onChange={setCurrent} />
    <output data-testid="draft">{JSON.stringify(current.provider)}</output>
  </>;
}
const draft = (): AppConfig["provider"] => JSON.parse(screen.getByTestId("draft").textContent!);

beforeEach(() => {
  ipc.invoke.mockReset();
  ipc.invoke.mockImplementation(async (command: string) => {
    if (command === "model_credentials_available") return true;
    if (command === "fetch_provider_models") return ["cheap-vision", "text-only"];
    return undefined;
  });
});
afterEach(cleanup);

async function choose(model = "cheap-vision") {
  await waitFor(() => expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: model });
  fireEvent.change(screen.getByLabelText("Find-on-screen model"), { target: { value: model } });
}

it("places the model selector beneath click_on and saves only after vision verification", async () => {
  let finish!: () => void;
  const probe = new Promise<void>((resolve) => { finish = resolve; });
  const original = ipc.invoke.getMockImplementation()!;
  ipc.invoke.mockImplementation((command, args) => command === "probe_provider_model_vision" ? probe : original(command, args));
  const initial = config();
  render(<Harness initial={initial} />);
  const group = await screen.findByRole("group", { name: "Finding and clicking things" });
  expect(within(group).getByLabelText("Find-on-screen model")).toBeTruthy();
  await choose();
  expect(screen.getByText("Checking screenshot support…")).toBeTruthy();
  expect(draft()).toEqual(initial.provider);
  finish();
  await screen.findByText("Screenshot support verified.");
  expect(draft().find_on_screen_models?.ollama).toBe("cheap-vision");
  expect(draft().ollama.model).toBe("main-local");
  expect(ipc.invoke).toHaveBeenCalledWith("probe_provider_model_vision", {
    provider: "ollama", endpoint: "http://127.0.0.1:11434", model: "cheap-vision",
  });
  fireEvent.click(screen.getByRole("button", { name: "Use main model" }));
  expect(draft().find_on_screen_models?.ollama).toBe("");
});

it("keeps the existing model when screenshot verification fails", async () => {
  const original = ipc.invoke.getMockImplementation()!;
  ipc.invoke.mockImplementation((command, args) => command === "probe_provider_model_vision"
    ? Promise.reject("This model does not support image input.") : original(command, args));
  const initial = config();
  render(<Harness initial={initial} />);
  await choose("text-only");
  expect((await screen.findByRole("alert")).textContent).toContain("does not support image input");
  expect(draft()).toEqual(initial.provider);
});

it("reuses native preset verification and preserves overrides for other providers", async () => {
  const initial = config("custom_api");
  initial.provider.find_on_screen_models = { ollama: "saved-local" };
  render(<Harness initial={initial} />);
  await choose();
  await screen.findByText("Screenshot support verified.");
  expect(draft().find_on_screen_models).toEqual({ ollama: "saved-local", custom_api: "cheap-vision" });
  expect(draft().custom_api).toEqual(initial.provider.custom_api);
  expect(ipc.invoke).toHaveBeenCalledWith("probe_provider_model_vision", {
    provider: "custom_api", endpoint: initial.provider.custom_api!.endpoint,
    model: "cheap-vision", customApi: customApiPreset("gemini"),
  });
});
