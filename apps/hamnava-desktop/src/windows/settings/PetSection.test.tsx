// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { AppConfig } from "../../types/core";
import { PetSection } from "./PetSection";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const config = {
  panel: { anchor: "bottom-right", snip_hotkey: "Alt+C", abort_hotkey: "Ctrl+Alt+X", show_in_captures: false },
} as AppConfig;
const LABEL = /Show Hamnava in meetings and recordings$/;

function show(userAgent: string) {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
  const onChange = vi.fn();
  render(<PetSection config={config} hotkeys={null} onChange={onChange} />);
  return onChange;
}

it("lets people show Hamnava in meetings, off to begin with", () => {
  const onChange = show("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  const toggle = screen.getByRole("switch", { name: LABEL });
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  fireEvent.click(toggle);
  expect(onChange).toHaveBeenCalledWith({ panel: { ...config.panel, show_in_captures: true } });
});

it("offers no switch on Linux, where Hamnava can't hide", () => {
  show("Mozilla/5.0 (X11; Linux x86_64)");
  expect(screen.queryByRole("switch", { name: LABEL })).toBeNull();
});
