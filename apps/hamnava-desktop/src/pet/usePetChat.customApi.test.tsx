// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { usePetChat } from "./usePetChat";

const commands = vi.hoisted(() => ({ petConfig: vi.fn(), disclosureStatus: vi.fn(), submitPrompt: vi.fn(), acknowledgeDisclosure: vi.fn(), abortSession: vi.fn(), petSnipClear: vi.fn(), renderMarkdown: vi.fn(), userComposing: vi.fn() }));
vi.mock("../bridge/coreCommands", () => commands);
vi.mock("../bridge/coreEvents", () => ({ onCoreEvent: async () => () => {} }));
vi.mock("../bridge/ttsCommands", () => ({ ttsNewPromptAttempt: async () => {} }));
const first = "https://generativelanguage.googleapis.com/v1beta/interactions";
const second = "https://api.z.ai/api/paas/v4/chat/completions";
afterEach(cleanup);
beforeEach(() => {
  vi.resetAllMocks();
  commands.petConfig.mockResolvedValue({ active: "custom_api", sprite: 96, custom_api_endpoint: first });
  commands.disclosureStatus.mockResolvedValue(false);
  commands.submitPrompt.mockResolvedValue(undefined);
  commands.acknowledgeDisclosure.mockResolvedValue(undefined);
});

it("discloses and submits the exact reviewed custom destination", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { expect(await result.current.send("task")).toBe("disclosure"); });
  expect(result.current.pendingDisclosure?.endpoint).toBe(first);
  expect(commands.disclosureStatus).toHaveBeenCalledWith("custom_api", first);
  await act(async () => { await result.current.confirmDisclosure(); });
  expect(commands.acknowledgeDisclosure).toHaveBeenCalledWith("custom_api", first);
  expect(commands.submitPrompt).toHaveBeenCalledWith("task", false, true, false, "custom_api", first);
});

it("does not acknowledge a new destination using an old confirmation", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  commands.petConfig.mockResolvedValue({ active: "custom_api", sprite: 96, custom_api_endpoint: second });
  await act(async () => { await result.current.confirmDisclosure(); });
  expect(commands.acknowledgeDisclosure).not.toHaveBeenCalled();
  expect(commands.submitPrompt).not.toHaveBeenCalled();
  expect(result.current.pendingDisclosure?.endpoint).toBe(second);
});

it("re-reviews a destination changed after the acknowledgement", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  commands.acknowledgeDisclosure.mockImplementation(async () => {
    commands.petConfig.mockResolvedValue({ active: "custom_api", sprite: 96, custom_api_endpoint: second });
  });
  await act(async () => { await result.current.confirmDisclosure(); });
  expect(commands.submitPrompt).not.toHaveBeenCalled();
  expect(result.current.pendingDisclosure?.endpoint).toBe(second);
});
