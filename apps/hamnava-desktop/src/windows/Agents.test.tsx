// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CoreEvent, WorkerInfo } from "../types/core";
import Agents from "./Agents";

vi.mock("../bridge/coreEvents", () => ({
  onCoreEvent: vi.fn(async (_handler: (event: CoreEvent) => void) => () => {}),
}));

let snapshot: WorkerInfo[] = [];
const invokeMock = vi.fn(async (cmd: string, _args?: unknown): Promise<unknown> =>
  cmd === "workers_snapshot" ? snapshot : undefined,
);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invokeMock(cmd, args),
}));

const worker = (id: string, over: Partial<WorkerInfo> = {}): WorkerInfo => ({
  id,
  name: `Worker ${id}`,
  brief: `brief of ${id}`,
  tasks: [],
  status: "working",
  ...over,
});

afterEach(cleanup);
beforeEach(() => {
  snapshot = [];
  invokeMock.mockClear();
});

async function shown(workers: WorkerInfo[]) {
  snapshot = workers;
  const view = render(<Agents />);
  if (workers.length > 0) await screen.findAllByRole("tab");
  else await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("workers_snapshot", undefined));
  return view;
}

const tabFor = (container: HTMLElement, id: string): HTMLElement => {
  const el = container.querySelector<HTMLElement>(`[data-worker-id="${id}"]`);
  if (el === null) throw new Error(`no tab for ${id}`);
  return el;
};

const calls = (cmd: string) => invokeMock.mock.calls.filter(([c]) => c === cmd);

it("shows one tab per worker with its status in words for screen readers", async () => {
  const statuses: [string, WorkerInfo["status"], string][] = [
    ["w1", "working", "working"],
    ["w2", "waiting_approval", "waiting for approval"],
    ["w3", "parked", "needs input"],
    ["w4", "done", "done"],
    ["w5", "blocked", "blocked"],
    ["w6", "failed", "failed"],
    ["w7", "stopped", "stopped"],
  ];
  const { container } = await shown(statuses.map(([id, status]) => worker(id, { status })));
  expect(screen.getAllByRole("tab")).toHaveLength(7);
  for (const [id, , words] of statuses) {
    expect(within(tabFor(container, id)).getByLabelText(words)).toBeTruthy();
  }
});

it("opens the card with brief and tasks, and closes it on Escape", async () => {
  const { container } = await shown([
    worker("a", {
      brief: "tidy the downloads folder",
      tasks: [
        { text: "list files", done: true },
        { text: "move files", done: false },
      ],
    }),
  ]);
  fireEvent.click(tabFor(container, "a"));
  const card = screen.getByRole("dialog", { name: "Worker a" });
  expect(within(card).getByText(/Worker a · working/)).toBeTruthy();
  expect(within(card).getByText(/Brief:/)).toBeTruthy();
  expect(within(card).getByText(/tidy the downloads folder/)).toBeTruthy();
  const boxes = within(card).getAllByRole("checkbox") as HTMLInputElement[];
  expect(boxes.map((b) => b.checked)).toEqual([true, false]);
  expect(boxes.every((b) => b.disabled)).toBe(true);
  expect(within(card).getByLabelText("list files")).toBeTruthy();

  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("clicking the open tab again closes the card", async () => {
  const { container } = await shown([worker("a")]);
  const tab = tabFor(container, "a");
  fireEvent.click(tab);
  expect(screen.getByRole("dialog")).toBeTruthy();
  fireEvent.click(tab);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("offers Stop for a live worker and Dismiss for a finished one, calling the right command", async () => {
  const { container } = await shown([
    worker("live", { status: "working" }),
    worker("fin", { status: "done" }),
  ]);
  fireEvent.click(tabFor(container, "live"));
  expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("stop_worker", { id: "live" }));

  fireEvent.click(tabFor(container, "fin"));
  expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("dismiss_worker", { id: "fin" }));
});

it("shows Stop all only when two or more workers are live", async () => {
  const one = await shown([worker("a"), worker("b", { status: "done" })]);
  expect(screen.queryByRole("button", { name: "Stop all" })).toBeNull();
  one.unmount();

  await shown([worker("a"), worker("b", { status: "parked" })]);
  fireEvent.click(screen.getByRole("button", { name: "Stop all" }));
  await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("stop_all_workers", undefined));
});

it("truncates a 40-character name and keeps the full name in the title", async () => {
  const name = "abcdefghij".repeat(4);
  const { container } = await shown([worker("a", { name })]);
  const tab = tabFor(container, "a");
  expect(tab.textContent).toContain(`${name.slice(0, 17)}…`);
  expect(tab.textContent).not.toContain(name);
  const titled = tab.title === name ? tab : tab.querySelector(`[title="${name}"]`);
  expect(titled).not.toBeNull();
});

it("tells Rust when the roster is empty", async () => {
  await shown([]);
  await waitFor(() => expect(calls("agents_roster_empty")).toHaveLength(1));
});

it("does not report an empty roster while workers are present", async () => {
  await shown([worker("a")]);
  await act(async () => {});
  expect(calls("agents_roster_empty")).toHaveLength(0);
});
