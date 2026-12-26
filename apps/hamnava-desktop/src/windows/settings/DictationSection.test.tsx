// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DictationSection } from "./DictationSection";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
afterEach(() => { cleanup(); invoke.mockReset(); });

class Rejection { constructor(readonly reason: string) {} }

/** Answers each command from a queue, so unrelated calls can't steal replies. */
function respond(replies: Record<string, unknown[]>) {
  invoke.mockImplementation((command: string, args?: { enabled?: boolean }) => {
    const queue = replies[command];
    if (command === "dictation_language" && !queue) return Promise.resolve("en");
    if (command === "dictation_hotkey" && !queue) return Promise.resolve("Ctrl+Alt+D");
    if (command === "dictation_set_polish") return Promise.resolve(args?.enabled);
    if (!queue?.length) return Promise.reject(new Error(`unexpected ${command}`));
    const reply = queue.shift();
    return reply instanceof Rejection ? Promise.reject(reply.reason) : Promise.resolve(reply);
  });
}

const calls = (command: string) => invoke.mock.calls.filter(([name]) => name === command);

it("installs only on request and requires a separate opt-in", async () => {
  respond({
    dictation_readiness: ["missing"],
    dictation_install: ["off"],
    dictation_set_enabled: ["on"],
    dictation_polish: [false, false],
  });
  render(<DictationSection />);
  const download = await screen.findByRole("button", { name: "Download dictation model" });
  expect(calls("dictation_readiness")).toHaveLength(1);
  expect(calls("dictation_install")).toHaveLength(0);
  fireEvent.click(download);
  const enable = await screen.findByRole("button", { name: "Enable dictation" });
  expect(calls("dictation_install")).toHaveLength(1);
  expect(calls("dictation_set_enabled")).toHaveLength(0);
  fireEvent.click(enable);
  await waitFor(() => expect(screen.queryByRole("button", { name: "Disable dictation" })).not.toBeNull());
  expect(calls("dictation_set_enabled")).toEqual([["dictation_set_enabled", { enabled: true }]]);
});

it("keeps AI cleanup off until the user opts in", async () => {
  respond({ dictation_readiness: ["on"], dictation_polish: [false] });
  render(<DictationSection />);
  const toggle = await screen.findByRole("switch", { name: /Clean up dictation with AI/ });
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
  expect(calls("dictation_set_polish")).toHaveLength(0);
  fireEvent.click(toggle);
  await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
  expect(calls("dictation_set_polish")).toEqual([["dictation_set_polish", { enabled: true }]]);
});

it("hides AI cleanup until the model is installed", async () => {
  respond({ dictation_readiness: ["missing"] });
  render(<DictationSection />);
  await screen.findByRole("button", { name: "Download dictation model" });
  expect(screen.queryByRole("switch")).toBeNull();
  expect(calls("dictation_polish")).toHaveLength(0);
});

function record(from: string) {
  const button = screen.getByRole("button", { name: from });
  fireEvent.click(button);
  fireEvent.keyDown(button, { code: "Space", ctrlKey: true, shiftKey: true });
}

it("saves a recorded shortcut right away and shows it", async () => {
  respond({
    dictation_readiness: ["on", "on"],
    dictation_polish: [false],
    dictation_set_hotkey: ["Ctrl+Shift+Space"],
  });
  render(<DictationSection />);
  await screen.findByText(/Hold Ctrl\+Alt\+D/);
  record("Ctrl+Alt+D");
  await screen.findByText(/Hold Ctrl\+Shift\+Space/);
  expect(calls("dictation_set_hotkey")).toEqual([["dictation_set_hotkey", { hotkey: "Ctrl+Shift+Space" }]]);
});

it("keeps the old shortcut and says why when the new one is taken", async () => {
  respond({
    dictation_readiness: ["on"],
    dictation_polish: [false],
    dictation_set_hotkey: [new Rejection("Ctrl+Shift+Space is already used by Hamnava or another app. Pick another.")],
  });
  render(<DictationSection />);
  await screen.findByText(/Hold Ctrl\+Alt\+D/);
  record("Ctrl+Alt+D");
  expect((await screen.findByRole("alert")).textContent).toContain("already used");
  expect(screen.getByRole("button", { name: "Ctrl+Alt+D" })).toBeTruthy();
});

it("saves the spoken language right away", async () => {
  respond({ dictation_readiness: ["on"], dictation_polish: [false], dictation_set_language: ["auto"] });
  render(<DictationSection />);
  const menu = await screen.findByRole<HTMLSelectElement>("combobox", { name: "Language" });
  await waitFor(() => expect(menu.disabled).toBe(false));
  expect(menu.value).toBe("en");
  fireEvent.change(menu, { target: { value: "auto" } });
  await waitFor(() => expect(menu.value).toBe("auto"));
  expect(calls("dictation_set_language")).toEqual([["dictation_set_language", { language: "auto" }]]);
});
