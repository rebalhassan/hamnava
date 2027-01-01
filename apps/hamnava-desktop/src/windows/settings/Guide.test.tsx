// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Stop } from "../../guide/progress";
import { loadProgress, markWelcomed, saveProgress, START, welcomed } from "../../guide/progress";
import type { AppConfig } from "../../types/core";
import { checkModel } from "./checkModel";
import { Guide } from "./Guide";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), configured: true, models: [] as string[] | Error }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("../../bridge/modelSetup", () => ({
  fetchProviderModels: async () => {
    if (ipc.models instanceof Error) throw ipc.models;
    return ipc.models;
  },
}));

const named = (name: string) => ipc.invoke.mock.calls.filter(([each]) => each === name);
const settle = () => act(async () => { await vi.advanceTimersByTimeAsync(300); });
const handlers = { onGo: vi.fn(), onChoose: vi.fn(), onDownload: vi.fn(), onDecline: vi.fn(), onFinish: vi.fn() };
type Extra = Partial<Parameters<typeof Guide>[0]>;
const guide = (stop: Stop, page: string, extra: Extra = {}) => (
  <Guide
    progress={{ stop, finished: [] }} page={page} credits={false} unsaved={false}
    check={{ state: "idle" }} voice={null} hotkeys={null} {...handlers} {...extra}
  />
);

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  localStorage.clear();
  ipc.configured = true;
  ipc.models = [];
  ipc.invoke.mockReset();
  ipc.invoke.mockImplementation(async (name: string) =>
    name === "account_status" ? { configured: ipc.configured, email: null, credits_enabled: false } : undefined);
  Object.values(handlers).forEach((each) => each.mockReset());
});
afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("offers starter credits only in a build that has them", async () => {
  ipc.configured = false;
  render(guide("model", "provider"));
  await settle();
  expect(screen.queryByText("Starter credits")).toBeNull();
  expect(screen.getByText("My own API key")).toBeTruthy();
  expect(screen.getByText(/anonymous usage and error reports/)).toBeTruthy();
  cleanup();
  ipc.configured = true;
  render(guide("model", "provider"));
  await settle();
  fireEvent.click(screen.getByText("Starter credits"));
  expect(handlers.onChoose).toHaveBeenCalledWith("credits");
});

it("points once at each thing, with a new box for the next", async () => {
  const fields = ["provider-key", "save"].map((name) => {
    const field = document.createElement("div");
    field.dataset.guide = name;
    return document.body.appendChild(field);
  });
  const { rerender } = render(guide("key", "provider"));
  await settle();
  await settle();
  expect(named("guide_point")).toHaveLength(1);
  rerender(guide("key", "provider", { unsaved: true }));
  await settle();
  expect(named("guide_clear")).toHaveLength(1);
  expect(named("guide_point")).toHaveLength(2);
  fireEvent.keyDown(window, { key: "a" });
  await settle();
  expect(named("guide_clear")).toHaveLength(2);
  expect(named("guide_point")).toHaveLength(2);
  fields.forEach((field) => field.remove());
});

it("only boxes a group of choices, and points at nothing that isn't there", async () => {
  render(guide("model", "provider"));
  await settle();
  expect(named("guide_point")[0][1]).toMatchObject({ target: { click: false } });
  cleanup();
  ipc.invoke.mockClear();
  render(guide("key", "provider"));
  await settle();
  expect(named("guide_point")).toHaveLength(0);
});

it("leads back after someone wanders off", () => {
  render(guide("key", "memory"));
  fireEvent.click(screen.getByRole("button", { name: "Back to setup" }));
  expect(handlers.onGo).toHaveBeenCalledWith("key");
});

it("goes on only once the model works, and says when it couldn't check", () => {
  const { rerender } = render(guide("key", "provider", { check: { state: "failed", line: "No.", fix: "Fix it." } }));
  expect(screen.queryByRole("button", { name: "Next" })).toBeNull();
  expect(screen.getByText("Fix it.")).toBeTruthy();
  rerender(guide("key", "provider", { check: { state: "unchecked" } }));
  expect(screen.getByText("That's saved.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(handlers.onGo).toHaveBeenCalledWith("speech", "provider");
});

it("keeps the tour optional", () => {
  render(guide("done", "voice", { progress: { stop: "done", finished: ["provider"] } }));
  fireEvent.click(screen.getByRole("button", { name: "Not now" }));
  expect(handlers.onFinish).toHaveBeenCalled();
  expect(handlers.onGo).not.toHaveBeenCalled();
});

it("resumes where setup was left, and starts over from a damaged record", () => {
  saveProgress({ stop: "voice", finished: ["provider"] });
  expect(loadProgress()).toEqual({ stop: "voice", finished: ["provider"] });
  for (const junk of ["{", '{"stop":"toString","finished":[]}', '{"stop":"voice"}']) {
    localStorage.setItem("hamnava.guide", junk);
    expect(loadProgress()).toEqual(START);
  }
  markWelcomed();
  expect(welcomed()).toBe(true);
});

const provider = (patch: object) =>
  ({ provider: { active: "ollama", ollama: { endpoint: "", model: "llava" }, openai_compat: { base_url: "" }, ...patch } }) as AppConfig;

it("checks the saved model honestly", async () => {
  ipc.models = new Error("offline");
  expect(await checkModel(provider({}))).toMatchObject({ state: "failed", line: "I couldn't reach Ollama." });
  ipc.models = [];
  expect(await checkModel(provider({}))).toMatchObject({ line: "Ollama has no models yet." });
  ipc.models = ["other"];
  expect(await checkModel(provider({}))).toMatchObject({ line: "Ollama doesn't have llava." });
  ipc.models = ["llava:latest"];
  expect(await checkModel(provider({}))).toEqual({ state: "works" });
  expect(await checkModel(provider({ active: "anthropic" }))).toEqual({ state: "works" });
  // Anyone can read OpenRouter's list, so it says nothing about the key.
  const openrouter = { active: "open_ai_compat", openai_compat: { base_url: "https://openrouter.ai/api/v1" } };
  expect(await checkModel(provider(openrouter))).toEqual({ state: "unchecked" });
});
