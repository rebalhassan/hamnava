import { describe, expect, it } from "vitest";
import type { CoreEvent, WorkerInfo, WorkerStatus } from "../types/core";
import { isLive, reduceRoster, removeWorker, type Roster } from "./roster";

const worker = (id: string, over: Partial<WorkerInfo> = {}): WorkerInfo => ({
  id,
  name: `Worker ${id}`,
  brief: "do the thing",
  tasks: [],
  status: "working",
  ...over,
});

describe("reduceRoster", () => {
  it("appends a spawned worker", () => {
    const roster: Roster = [worker("a")];
    const next = reduceRoster(roster, { WorkerSpawned: { worker: worker("b") } });
    expect(next.map((w) => w.id)).toEqual(["a", "b"]);
  });

  it("replaces a spawned worker whose id already exists, in place", () => {
    const roster: Roster = [worker("a"), worker("b")];
    const next = reduceRoster(roster, {
      WorkerSpawned: { worker: worker("a", { name: "Renamed" }) },
    });
    expect(next.map((w) => w.id)).toEqual(["a", "b"]);
    expect(next[0]?.name).toBe("Renamed");
  });

  it("updates the status of the matching worker only", () => {
    const roster: Roster = [worker("a"), worker("b")];
    const next = reduceRoster(roster, {
      WorkerStatusChanged: { id: "b", status: "parked" },
    });
    expect(next[0]?.status).toBe("working");
    expect(next[1]?.status).toBe("parked");
  });

  it("updates the tasks of the matching worker", () => {
    const tasks = [{ text: "one", done: true }];
    const next = reduceRoster([worker("a")], {
      WorkerTasksChanged: { id: "a", tasks },
    });
    expect(next[0]?.tasks).toEqual(tasks);
  });

  it("ignores a status change for an unknown id and returns the same array", () => {
    const roster: Roster = [worker("a")];
    const next = reduceRoster(roster, {
      WorkerStatusChanged: { id: "zzz", status: "done" },
    });
    expect(next).toBe(roster);
  });

  it("ignores a tasks change for an unknown id and returns the same array", () => {
    const roster: Roster = [worker("a")];
    const next = reduceRoster(roster, {
      WorkerTasksChanged: { id: "zzz", tasks: [] },
    });
    expect(next).toBe(roster);
  });

  it("keeps the tab of an ended worker and records its final status", () => {
    const roster: Roster = [worker("a")];
    const next = reduceRoster(roster, {
      WorkerEnded: { id: "a", name: "A", status: "failed", summary: "boom" },
    });
    expect(next).toHaveLength(1);
    expect(next[0]?.status).toBe("failed");
  });

  it("returns the same array for an unrelated event", () => {
    const roster: Roster = [worker("a")];
    const event: CoreEvent = { AgentSaid: { text: "hi" } };
    expect(reduceRoster(roster, event)).toBe(roster);
  });
});

describe("removeWorker", () => {
  it("removes only the worker with that id", () => {
    const next = removeWorker([worker("a"), worker("b")], "a");
    expect(next.map((w) => w.id)).toEqual(["b"]);
  });
});

describe("isLive", () => {
  it.each<[WorkerStatus, boolean]>([
    ["working", true],
    ["waiting_approval", true],
    ["parked", true],
    ["done", false],
    ["blocked", false],
    ["failed", false],
    ["stopped", false],
  ])("%s -> %s", (status, live) => {
    expect(isLive(status)).toBe(live);
  });
});
