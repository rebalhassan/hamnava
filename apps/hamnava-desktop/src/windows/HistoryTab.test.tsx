// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
const commands = vi.hoisted(() => ({
  threadFiles: vi.fn(),
  threadDelete: vi.fn(),
  threadRead: vi.fn(),
}));
vi.mock("../bridge/coreCommands", () => commands);
import { formatBytes, HistoryTab } from "./HistoryTab";
afterEach(cleanup);

const file = (id: string, title: string) => ({ id, title, started_ms: 0, entries: 3, bytes: 2048 });

it("shows the folder and each thread with its size, and deletes an old one", async () => {
  commands.threadFiles
    .mockResolvedValueOnce({ dir: "/data/threads", current: "now", threads: [file("now", "hello"), file("a", "find the file")] })
    .mockResolvedValueOnce({ dir: "/data/threads", current: "now", threads: [] });
  commands.threadDelete.mockResolvedValue(undefined);
  render(<HistoryTab />);
  expect(await screen.findByText("/data/threads")).toBeTruthy();
  expect(screen.getByText("find the file")).toBeTruthy();
  expect(screen.getAllByText(/3 entries · 2\.0 KB/)).toHaveLength(2);
  expect((screen.getByRole("button", { name: "Delete hello" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Delete find the file" }));
  fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(commands.threadDelete).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Delete find the file" }));
  fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
  await waitFor(() => expect(commands.threadDelete).toHaveBeenCalledWith("a"));
  expect(await screen.findByText("No conversations saved yet.")).toBeTruthy();
});

it("keeps the history pane constrained to its viewport", () => {
  commands.threadFiles.mockResolvedValue({ dir: "/d", current: null, threads: [] });
  const { container } = render(<HistoryTab />);
  expect(container.firstElementChild?.className.split(" ")).toContain("min-w-0");
});

it("opens a transcript with a marker on every entry", async () => {
  commands.threadFiles.mockResolvedValue({ dir: "/d", current: "now", threads: [file("now", "move it")] });
  commands.threadRead.mockResolvedValue({
    id: "now",
    started_ms: 0,
    entries: [
      { kind: "user", text: "move it", at_ms: 0 },
      { kind: "permission", text: "Asked: Drag", at_ms: 0 },
      { kind: "tool", text: "drag: done", at_ms: 0 },
      { kind: "assistant", text: "Task done.", at_ms: 0 },
    ],
  });
  render(<HistoryTab />);
  fireEvent.click(await screen.findByText("move it"));
  expect(await screen.findByText("This session")).toBeTruthy();
  for (const marker of [/^Permission$/, /^Tool$/, /^Task done\.$/]) expect(screen.getByText(marker)).toBeTruthy();
  expect(screen.getByText("You:")).toBeTruthy();
  expect(screen.getByText("Hamnava:")).toBeTruthy();
  expect(screen.getByText("drag: done")).toBeTruthy();
});

it("formats sizes", () => {
  expect(formatBytes(512)).toBe("512 B");
  expect(formatBytes(3 * 1024 * 1024)).toBe("3.0 MB");
});

it("shows a worker's message collapsed under 'Message from {name}' until expanded", async () => {
  commands.threadFiles.mockResolvedValue({ dir: "/d", current: "now", threads: [file("now", "write it")] });
  commands.threadRead.mockResolvedValue({
    id: "now",
    started_ms: 0,
    entries: [
      { kind: "user", text: "write it", at_ms: 0 },
      { kind: "worker", from: "Bone writer", text: "Wrote the chapter.\nTwo files changed.", at_ms: 0 },
      { kind: "worker", text: "No name here.", at_ms: 0 },
    ],
  });
  const { container } = render(<HistoryTab />);
  fireEvent.click(await screen.findByText("write it"));
  const summary = await screen.findByText("Message from Bone writer");
  expect(screen.getByText("Message from a helper")).toBeTruthy();
  const details = container.querySelector("details") as HTMLDetailsElement;
  expect(details.open).toBe(false);
  expect(details.contains(summary)).toBe(true);
  fireEvent.click(summary);
  expect(details.open).toBe(true);
  expect(screen.getByText(/Wrote the chapter\./).textContent).toContain("Two files changed.");
});
