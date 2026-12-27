// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { ModelStatus } from "../bridge/coreCommands";
import { ModelDownload } from "./ModelDownload";

afterEach(cleanup);

const idle: ModelStatus = { installed: false, downloading: false, progress: 0, error: null };

function show(status: Partial<ModelStatus>, disabled = false) {
  const onStart = vi.fn();
  const onCancel = vi.fn();
  render(
    <ModelDownload
      size="386 MB"
      status={{ ...idle, ...status }}
      disabled={disabled}
      onStart={onStart}
      onCancel={onCancel}
    />,
  );
  return { onStart, onCancel };
}

it("offers the download with its size", () => {
  const { onStart } = show({});
  fireEvent.click(screen.getByRole("button", { name: "Download (386 MB)" }));
  expect(onStart).toHaveBeenCalledOnce();
  expect(screen.queryByRole("progressbar")).toBeNull();
});

it("shows progress and a way to cancel while downloading", () => {
  const { onCancel } = show({ downloading: true, progress: 0.4 });
  const bar = screen.getByRole<HTMLProgressElement>("progressbar", { name: "Model download" });
  expect(bar.value).toBe(0.4);
  expect(screen.getByText("40%")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Download/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Cancel download" }));
  expect(onCancel).toHaveBeenCalledOnce();
});

it("shows what went wrong and offers a retry", () => {
  const { onStart } = show({ error: "Couldn't download the voice model." });
  expect(screen.getByRole("alert").textContent).toBe("Couldn't download the voice model.");
  fireEvent.click(screen.getByRole("button", { name: "Retry download" }));
  expect(onStart).toHaveBeenCalledOnce();
});

it("can be disabled while a request is on its way", () => {
  show({}, true);
  expect(screen.getByRole<HTMLButtonElement>("button").disabled).toBe(true);
});
