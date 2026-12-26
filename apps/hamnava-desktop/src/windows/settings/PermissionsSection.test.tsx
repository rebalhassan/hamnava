// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SystemPermissions } from "../../bridge/permissionCommands";
import { PermissionsSection } from "./PermissionsSection";

const commands = vi.hoisted(() => ({
  systemPermissions: vi.fn(),
  requestSystemPermission: vi.fn(),
  openSystemPermissionSettings: vi.fn(),
}));
vi.mock("../../bridge/permissionCommands", () => commands);

const RESTART = "Turn Hamnava on in System Settings, then quit and reopen Hamnava.";
const mockPermissions = (status: SystemPermissions) =>
  commands.systemPermissions.mockResolvedValue(status);

beforeEach(() => {
  mockPermissions({ screenRecording: "missing", accessibility: "granted" });
  commands.requestSystemPermission.mockResolvedValue(false);
  commands.openSystemPermissionSettings.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it("renders nothing when no permission is needed", async () => {
  mockPermissions({ screenRecording: "not_needed", accessibility: "not_needed" });
  const { container } = render(<PermissionsSection />);
  // Let the status arrive first: an unloaded section is empty too.
  await act(async () => {});
  expect(commands.systemPermissions).toHaveBeenCalled();
  expect(container.innerHTML).toBe("");
});

it("offers to grant a missing permission and opens Settings when the prompt does not grant it", async () => {
  render(<PermissionsSection />);
  const allow = await screen.findByRole("button", { name: "Allow Screen Recording" });
  expect(screen.getByText("Allowed")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
  expect(screen.queryByText(RESTART)).toBeNull();
  fireEvent.click(allow);
  expect(await screen.findByText(RESTART)).toBeTruthy();
  expect(commands.requestSystemPermission).toHaveBeenCalledWith("screen_recording");
  await waitFor(() =>
    expect(commands.openSystemPermissionSettings).toHaveBeenCalledWith("screen_recording"),
  );
});

it("does not open Settings when the prompt grants the permission", async () => {
  commands.requestSystemPermission.mockResolvedValue(true);
  render(<PermissionsSection />);
  const allow = await screen.findByRole("button", { name: "Allow Screen Recording" });
  mockPermissions({ screenRecording: "granted", accessibility: "granted" });
  fireEvent.click(allow);
  await waitFor(() => expect(screen.getAllByText("Allowed")).toHaveLength(2));
  expect(commands.openSystemPermissionSettings).not.toHaveBeenCalled();
});

it("reads the status again when the window regains focus", async () => {
  render(<PermissionsSection />);
  await screen.findByRole("button", { name: "Allow Screen Recording" });
  mockPermissions({ screenRecording: "granted", accessibility: "granted" });
  fireEvent.focus(window);
  await waitFor(() => expect(screen.getAllByText("Allowed")).toHaveLength(2));
});

it("says so when the status can't be read", async () => {
  commands.systemPermissions.mockRejectedValue({ Forbidden: "settings" });
  render(<PermissionsSection />);
  expect((await screen.findByRole("alert")).textContent).toBe("Couldn't check permissions.");
});

it.each(["requestSystemPermission", "openSystemPermissionSettings"] as const)(
  "shows a plain message when %s fails",
  async (command) => {
    commands[command].mockRejectedValue({ InvalidInput: "raw detail" });
    render(<PermissionsSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Allow Screen Recording" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "Couldn't open System Settings. Open it yourself and look under Privacy & Security.",
    );
  },
);
