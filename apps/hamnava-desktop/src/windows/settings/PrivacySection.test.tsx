// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PrivacySection } from "./PrivacySection";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => {
  cleanup();
  invoke.mockReset();
});

const toggle = () => screen.getByRole("switch") as HTMLButtonElement;

it("turns reports off at once", async () => {
  let enabled = true;
  invoke.mockImplementation(async (command: string, args?: { enabled: boolean }) => {
    if (command === "telemetry_set_enabled") enabled = args?.enabled ?? enabled;
    return { available: true, enabled };
  });
  render(<PrivacySection />);
  await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
  fireEvent.click(toggle());
  await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("false"));
  expect(invoke).toHaveBeenCalledWith("telemetry_set_enabled", { enabled: false });
});

it("says so when the build sends nothing", async () => {
  invoke.mockResolvedValue({ available: false, enabled: false });
  render(<PrivacySection />);
  expect(await screen.findByText("This build doesn't send reports.")).toBeTruthy();
  expect(toggle().disabled).toBe(true);
});
