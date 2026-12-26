import { useCallback, useEffect, useState } from "react";
import { dismissWorker, workersSnapshot } from "../bridge/coreCommands";
import { onCoreEvent } from "../bridge/coreEvents";
import type { CoreEvent, WorkerId } from "../types/core";
import { reduceRoster, removeWorker, type Roster } from "./roster";

export interface WorkerRoster {
  roster: Roster;
  /** False until the first snapshot arrived (or failed). */
  loaded: boolean;
  /** Dismisses a worker and drops its tab once the core accepted it. */
  dismiss: (id: WorkerId) => Promise<void>;
}

/**
 * The worker roster: the core's snapshot, then every worker event. Events
 * that arrive while the snapshot loads are kept and replayed on top of it,
 * so a window that opens late or reloads misses nothing.
 */
export function useWorkerRoster(): WorkerRoster {
  const [roster, setRoster] = useState<Roster>([]);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    let buffer: CoreEvent[] | null = [];
    const subscribed = onCoreEvent((event: CoreEvent) => {
      if (buffer) buffer.push(event);
      else setRoster((current) => reduceRoster(current, event));
    }).then((stop) => {
      if (cancelled) stop();
      else unlisten = stop;
    });
    void subscribed
      .then(() => workersSnapshot())
      .then(
        (snapshot) => {
          if (cancelled) return;
          const pending = buffer ?? [];
          buffer = null;
          setRoster(pending.reduce(reduceRoster, snapshot as Roster));
          setLoaded(true);
        },
        () => {
          if (cancelled) return;
          const pending = buffer ?? [];
          buffer = null;
          setRoster((current) => pending.reduce(reduceRoster, current));
          setLoaded(true);
        },
      );
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const dismiss = useCallback(async (id: WorkerId) => {
    await dismissWorker(id);
    setRoster((current) => removeWorker(current, id));
  }, []);

  return { roster, loaded, dismiss };
}
