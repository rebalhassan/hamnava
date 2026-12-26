// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { HotkeyRecorder } from "./HotkeyRecorder";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("records Alt+Windows on release on Windows", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const onChange = vi.fn();
  render(<HotkeyRecorder value="Ctrl+K" onChange={onChange} />);
  const button = screen.getByRole("button");
  fireEvent.click(button);
  fireEvent.keyDown(button, { code: "MetaLeft", altKey: true, metaKey: true });
  expect(onChange).not.toHaveBeenCalled();
  fireEvent.keyUp(button, { code: "MetaLeft", altKey: true });
  expect(onChange).toHaveBeenCalledExactlyOnceWith("Alt+Super");
});

it("still records Alt+Windows plus a third key normally", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const onChange = vi.fn();
  render(<HotkeyRecorder value="Ctrl+K" onChange={onChange} />);
  const button = screen.getByRole("button");
  fireEvent.click(button);
  fireEvent.keyDown(button, { code: "KeyK", altKey: true, metaKey: true });
  fireEvent.keyUp(button, { code: "MetaLeft", altKey: true });
  expect(onChange).toHaveBeenCalledExactlyOnceWith("Alt+Super+K");
});

it("does not enable modifier-only recording on Linux", () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Linux x86_64");
  const onChange = vi.fn();
  render(<HotkeyRecorder value="Ctrl+K" onChange={onChange} />);
  const button = screen.getByRole("button");
  fireEvent.click(button);
  fireEvent.keyDown(button, { code: "MetaLeft", altKey: true, metaKey: true });
  fireEvent.keyUp(button, { code: "MetaLeft", altKey: true });
  expect(onChange).not.toHaveBeenCalled();
});
