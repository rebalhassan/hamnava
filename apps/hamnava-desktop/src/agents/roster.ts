import type { CoreEvent, WorkerId, WorkerInfo, WorkerStatus } from "../types/core";

/** The session's workers in spawn order, live and finished. */
export type Roster = readonly WorkerInfo[];

/** Statuses of a worker that is still running or can still go on. */
export const isLive = (status: WorkerStatus): boolean =>
  status === "working" || status === "waiting_approval" || status === "parked";

const update = (roster: Roster, id: WorkerId, change: (worker: WorkerInfo) => WorkerInfo): Roster => {
  const index = roster.findIndex((worker) => worker.id === id);
  if (index < 0) return roster;
  const next = roster.slice();
  next[index] = change(roster[index]);
  return next;
};

/** The roster after one core event; unrelated events return it unchanged. */
export const reduceRoster = (roster: Roster, event: CoreEvent): Roster => {
  if ("WorkerSpawned" in event) {
    const { worker } = event.WorkerSpawned;
    const index = roster.findIndex((w) => w.id === worker.id);
    if (index < 0) return [...roster, worker];
    const next = roster.slice();
    next[index] = worker;
    return next;
  }
  if ("WorkerStatusChanged" in event) {
    const { id, status } = event.WorkerStatusChanged;
    return update(roster, id, (worker) => ({ ...worker, status }));
  }
  if ("WorkerTasksChanged" in event) {
    const { id, tasks } = event.WorkerTasksChanged;
    return update(roster, id, (worker) => ({ ...worker, tasks }));
  }
  if ("WorkerEnded" in event) {
    const { id, status } = event.WorkerEnded;
    return update(roster, id, (worker) => ({ ...worker, status }));
  }
  return roster;
};

/** The roster without `id`, after the user dismissed it. */
export const removeWorker = (roster: Roster, id: WorkerId): Roster =>
  roster.some((worker) => worker.id === id) ? roster.filter((worker) => worker.id !== id) : roster;
