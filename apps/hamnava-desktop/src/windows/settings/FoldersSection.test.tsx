// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FoldersSection } from "./FoldersSection";

const commands = vi.hoisted(() => ({
  filesGranted: vi.fn(),
  filesPickFolder: vi.fn(),
  filesGrant: vi.fn(),
  filesRevoke: vi.fn(),
  searchKeyStatus: vi.fn(),
  searchKeySet: vi.fn(),
  searchKeyClear: vi.fn(),
}));
vi.mock("../../bridge/coreCommands", () => commands);

beforeEach(() => {
  commands.filesGranted.mockResolvedValue(["C:\\Users\\me\\Essays"]);
  commands.filesPickFolder.mockResolvedValue("C:\\Users\\me\\Notes");
  commands.filesGrant.mockResolvedValue(["C:\\Users\\me\\Essays", "C:\\Users\\me\\Notes"]);
  commands.filesRevoke.mockResolvedValue([]);
  commands.searchKeyStatus.mockResolvedValue(false);
  commands.searchKeySet.mockResolvedValue(undefined);
  commands.searchKeyClear.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it("lists the granted folders", async () => {
  render(<FoldersSection />);
  expect(await screen.findByText("C:\\Users\\me\\Essays")).toBeTruthy();
  expect(screen.getByText("Folders Hamnava can work in")).toBeTruthy();
});

it("names Documents/Hamnava when no folder is granted", async () => {
  commands.filesGranted.mockResolvedValue([]);
  render(<FoldersSection />);
  expect(await screen.findByText(/Documents\/Hamnava/)).toBeTruthy();
});

it("adds the picked folder and shows the list the app returns", async () => {
  render(<FoldersSection />);
  await screen.findByText("C:\\Users\\me\\Essays");
  fireEvent.click(screen.getByRole("button", { name: "Add folder" }));
  expect(await screen.findByText("C:\\Users\\me\\Notes")).toBeTruthy();
  expect(commands.filesGrant).toHaveBeenCalledWith("C:\\Users\\me\\Notes");
});

it("does nothing when the picker is cancelled", async () => {
  commands.filesPickFolder.mockResolvedValue(null);
  render(<FoldersSection />);
  await screen.findByText("C:\\Users\\me\\Essays");
  fireEvent.click(screen.getByRole("button", { name: "Add folder" }));
  await waitFor(() => expect(commands.filesPickFolder).toHaveBeenCalled());
  expect(commands.filesGrant).not.toHaveBeenCalled();
});

it("shows the sentence when a folder is refused", async () => {
  commands.filesGrant.mockRejectedValue(
    "Hamnava can't work in a whole drive. Pick a folder inside it instead.",
  );
  render(<FoldersSection />);
  await screen.findByText("C:\\Users\\me\\Essays");
  fireEvent.click(screen.getByRole("button", { name: "Add folder" }));
  expect((await screen.findByRole("alert")).textContent).toBe(
    "Hamnava can't work in a whole drive. Pick a folder inside it instead.",
  );
});

it("removes a folder", async () => {
  render(<FoldersSection />);
  await screen.findByText("C:\\Users\\me\\Essays");
  fireEvent.click(screen.getByRole("button", { name: "Remove C:\\Users\\me\\Essays" }));
  await waitFor(() => expect(screen.queryByText("C:\\Users\\me\\Essays")).toBeNull());
  expect(commands.filesRevoke).toHaveBeenCalledWith("C:\\Users\\me\\Essays");
});

it("saves a search key and then only says it is saved", async () => {
  render(<FoldersSection />);
  const field = await screen.findByLabelText("Tavily API key");
  fireEvent.change(field, { target: { value: "tvly-secret" } });
  fireEvent.click(screen.getByRole("button", { name: "Save key" }));
  expect(await screen.findByText("Saved")).toBeTruthy();
  expect(commands.searchKeySet).toHaveBeenCalledWith("tvly-secret");
  expect(document.body.textContent).not.toContain("tvly-secret");
  expect(screen.queryByDisplayValue("tvly-secret")).toBeNull();
});

it("never shows a stored key, only that one is saved, and can forget it", async () => {
  commands.searchKeyStatus.mockResolvedValue(true);
  render(<FoldersSection />);
  expect(await screen.findByText("Saved")).toBeTruthy();
  expect(screen.queryByLabelText("Tavily API key")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Remove key" }));
  expect(await screen.findByLabelText("Tavily API key")).toBeTruthy();
  expect(commands.searchKeyClear).toHaveBeenCalled();
});
