// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CoreEvent, WorkerInfo } from "../types/core";
import { useWorkerRoster } from "./useWorkerRoster";

let subscribed = false;
let emit: (event: CoreEvent) => void = () => {};
vi.mock("../bridge/coreEvents", () => ({
  onCoreEvent: vi.fn(async (handler: (event: CoreEvent) => void) => {
    emit = handler;
    subscribed = true;
    return () => {};
  }),
}));

let resolveSnapshot: (workers: WorkerInfo[]) => void = () => {};
let dismissResult: "ok" | "fail" = "ok";
const invokeMock = vi.fn(async (cmd: string, _args?: unknown): Promise<unknown> => {
  if (cmd === "workers_snapshot") {
    return new Promise<WorkerInfo[]>((resolve) => {
      resolveSnapshot = resolve;
    });
  }
  if (cmd === "dismiss_worker") {
    if (dismissResult === "fail") throw new Error("nope");
    return undefined;
  }
  return undefined;
});
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invokeMock(cmd, args),
}));

const worker = (id: string, over: Partial<WorkerInfo> = {}): WorkerInfo => ({
  id,
  name: `Worker ${id}`,
  brief: "brief",
  tasks: [],
  status: "working",
  ...over,
});

afterEach(cleanup);
beforeEach(() => {
  emit = () => {};
  subscribed = false;
  dismissResult = "ok";
  invokeMock.mockClear();
});

async function mounted() {
  const hook = renderHook(useWorkerRoster);
  await waitFor(() => expect(subscribed).toBe(true));
  await waitFor(() =>
    expect(invokeMock).toHaveBeenCalledWith("workers_snapshot", undefined),
  );
  return hook;
}

it("starts from the snapshot, then applies events that arrive after it", async () => {
  const { result } = await mounted();
  await act(async () => resolveSnapshot([worker("a")]));
  expect(result.current.roster.map((w) => w.id)).toEqual(["a"]);

  act(() => emit({ WorkerSpawned: { worker: worker("b") } }));
  act(() => emit({ WorkerStatusChanged: { id: "a", status: "parked" } }));
  expect(result.current.roster.map((w) => w.id)).toEqual(["a", "b"]);
  expect(result.current.roster[0]?.status).toBe("parked");
});

it("does not lose an event that arrives before the snapshot resolves", async () => {
  const { result } = await mounted();
  act(() => emit({ WorkerSpawned: { worker: worker("b") } }));
  act(() => emit({ WorkerStatusChanged: { id: "a", status: "done" } }));
  await act(async () => resolveSnapshot([worker("a")]));
  expect(result.current.roster.map((w) => w.id)).toEqual(["a", "b"]);
  expect(result.current.roster[0]?.status).toBe("done");
});

it("dismiss removes the worker after the command succeeds", async () => {
  const { result } = await mounted();
  await act(async () => resolveSnapshot([worker("a"), worker("b")]));
  await act(async () => {
    await result.current.dismiss("a");
  });
  expect(invokeMock).toHaveBeenCalledWith("dismiss_worker", { id: "a" });
  expect(result.current.roster.map((w) => w.id)).toEqual(["b"]);
});

it("a failed dismiss keeps the worker", async () => {
  dismissResult = "fail";
  const { result } = await mounted();
  await act(async () => resolveSnapshot([worker("a")]));
  await act(async () => {
    await result.current.dismiss("a").catch(() => {});
  });
  expect(result.current.roster.map((w) => w.id)).toEqual(["a"]);
});
