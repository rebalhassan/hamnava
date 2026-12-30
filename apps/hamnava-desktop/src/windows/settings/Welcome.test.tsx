// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ModelStatus, VoiceStatus } from "../../bridge/coreCommands";
import { Welcome, markWelcomed, welcomed } from "./Welcome";

beforeEach(() => localStorage.clear());
afterEach(cleanup);

const idle: ModelStatus = { installed: false, downloading: false, progress: 0, error: null };
const windows: VoiceStatus = {
  holdSupported: true,
  config: { enabled: true, hotkey: "F9", mode: "hold", model: "cohere_nano" },
  base: idle,
  small: idle,
  nano: idle,
  inUse: null,
  askFirst: false,
  activeSession: null,
};

function show(voice: Partial<VoiceStatus> | null) {
  const actions = { onDismiss: vi.fn(), onDownload: vi.fn(), onCancel: vi.fn(), onDecline: vi.fn() };
  render(<Welcome hotkeys={null} voice={voice && { ...windows, ...voice }} {...actions} />);
  return actions;
}
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

it("shows the user's real hotkeys and remembers dismissal", () => {
  let dismissed = false;
  const key = (accelerator: string, active = true) => ({ accelerator, active, error: null });
  render(
    <Welcome
      hotkeys={{ chat: key("Ctrl+Space"), snip: key("Ctrl+Shift+A"), voice: key("F9"), abort: key("Esc") }}
      voice={null}
      onDownload={vi.fn()}
      onCancel={vi.fn()}
      onDecline={vi.fn()}
      onDismiss={() => {
        markWelcomed();
        dismissed = true;
      }}
    />,
  );
  expect(screen.getByText("Ctrl+Shift+A")).toBeTruthy();
  expect(screen.getByText("Ctrl+Space")).toBeTruthy();
  expect(welcomed()).toBe(false);
  click("Got it");
  expect(dismissed && welcomed()).toBe(true);
});

it("shows the running download, and Got it leaves it running", () => {
  const actions = show({ nano: { ...idle, downloading: true, progress: 0.4 } });
  expect(
    screen.getByText("Downloading the voice model (386 MB). You can type to Hamnava until it's ready."),
  ).toBeTruthy();
  expect(screen.getByRole<HTMLProgressElement>("progressbar", { name: "Model download" }).value).toBe(0.4);
  click("Got it");
  expect(actions.onDismiss).toHaveBeenCalledOnce();
  expect(actions.onCancel).not.toHaveBeenCalled();
  click("Cancel download");
  expect(actions.onCancel).toHaveBeenCalledOnce();
});

it("names the smaller model where Nano can't run", () => {
  show({ nano: null, base: { ...idle, downloading: true } });
  expect(screen.getByText(/^Downloading the voice model \(60 MB\)\./)).toBeTruthy();
});

it("asks before using a metered connection", () => {
  const actions = show({ askFirst: true });
  expect(
    screen.getByText("Hamnava needs a voice model (386 MB). You're on a metered connection, so it hasn't started."),
  ).toBeTruthy();
  click("Download now");
  expect(actions.onDownload).toHaveBeenCalledOnce();
  click("Not now");
  expect(actions.onDecline).toHaveBeenCalledOnce();
});

it("shows a failure with a retry", () => {
  const actions = show({ nano: { ...idle, error: "Couldn't download the voice model." } });
  expect(screen.getByRole("alert").textContent).toBe("Couldn't download the voice model.");
  click("Retry download");
  expect(actions.onDownload).toHaveBeenCalledOnce();
});

it("retries the model that failed, not the recommended one", () => {
  const actions = show({ small: { ...idle, error: "Couldn't download the voice model." } });
  click("Retry download");
  expect(actions.onDownload).toHaveBeenCalledWith("small_en_q5");
});

it("offers the model that was picked on a metered connection", () => {
  const config = { ...windows.config, model: "small_en_q5" as const };
  const actions = show({ config, askFirst: true });
  expect(screen.getByText(/^Hamnava needs a voice model \(190 MB\)\./)).toBeTruthy();
  click("Download now");
  expect(actions.onDownload).toHaveBeenCalledWith("small_en_q5");
});

it("says where to find the download after a cancel", () => {
  show({});
  expect(
    screen.getByText("Voice needs a model. You can download it any time under Voice input."),
  ).toBeTruthy();
  expect(screen.queryByRole("button", { name: /download/i })).toBeNull();
});

it("says when voice is ready", () => {
  show({ nano: { ...idle, installed: true }, inUse: "cohere_nano" });
  expect(screen.getByText("Voice is ready.")).toBeTruthy();
});

it("says nothing about voice until its state is known", () => {
  show(null);
  expect(screen.queryByText(/Voice needs a model/)).toBeNull();
});
