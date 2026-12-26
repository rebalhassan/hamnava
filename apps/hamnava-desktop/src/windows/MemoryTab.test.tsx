// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MemoryTab } from "./MemoryTab";

const api = vi.hoisted(() => ({
  memoryList: vi.fn(),
  memorySearch: vi.fn(),
  memoryDelete: vi.fn(),
}));
vi.mock("../bridge/coreCommands", () => api);

const node = (id: string, kind: string, name: string) => ({
  id, kind, name, attrs: null, salience: 1, created_at: 0, updated_at: 0, pinned: false, source: "chat",
});

beforeEach(() => {
  api.memoryList.mockReset().mockResolvedValue([
    node("1", "Person", "Rebal"),
    node("2", "Preference", "Prefers Linux"),
    node("3", "Person", "Sam"),
  ]);
  api.memorySearch.mockReset().mockResolvedValue([]);
  api.memoryDelete.mockReset().mockResolvedValue(undefined);
});
afterEach(cleanup);

it("groups remembered nodes by kind", async () => {
  render(<MemoryTab />);
  const people = await screen.findByRole("region", { name: "Person" });
  expect(people.textContent).toContain("Rebal");
  expect(people.textContent).toContain("Sam");
  expect(screen.getByRole("region", { name: "Preference" }).textContent).toContain("Prefers Linux");
});

it("shows guidance when nothing is remembered", async () => {
  api.memoryList.mockResolvedValue([]);
  render(<MemoryTab />);
  await screen.findByText(/Nothing remembered yet/);
});

it("deletes only after confirmation and refreshes the list", async () => {
  render(<MemoryTab />);
  fireEvent.click(await screen.findByRole("button", { name: "Delete Rebal" }));
  expect(api.memoryDelete).not.toHaveBeenCalled();
  await act(async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
  });
  expect(api.memoryDelete).toHaveBeenCalledWith("1");
  await waitFor(() => expect(api.memoryList).toHaveBeenCalledTimes(2));
});

it("cancelling the confirmation keeps the memory", async () => {
  render(<MemoryTab />);
  fireEvent.click(await screen.findByRole("button", { name: "Delete Sam" }));
  fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(api.memoryDelete).not.toHaveBeenCalled();
});

it("searches as you type and explains an empty result", async () => {
  render(<MemoryTab />);
  await screen.findByRole("region", { name: "Person" });
  fireEvent.change(screen.getByLabelText("Search memory"), { target: { value: "zebra" } });
  await screen.findByText(/Nothing in memory matches "zebra"/);
  expect(api.memorySearch).toHaveBeenCalledWith("zebra");
});

it("reports a read failure instead of an empty list", async () => {
  api.memoryList.mockRejectedValue(new Error("locked"));
  render(<MemoryTab />);
  await screen.findByRole("alert");
  expect(screen.queryByText(/Nothing remembered yet/)).toBeNull();
});
