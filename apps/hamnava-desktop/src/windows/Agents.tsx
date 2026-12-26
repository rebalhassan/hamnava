import { useCallback, useEffect, useRef, useState, type JSX } from "react";
import {
  agentsRosterEmpty,
  agentsTabRects,
  stopAllWorkers,
  stopWorker,
} from "../bridge/coreCommands";
import { collectTabRects } from "../agents/tabHits";
import { useTabsClickThrough } from "../agents/useTabsClickThrough";
import { isLive } from "../agents/roster";
import { useWorkerRoster } from "../agents/useWorkerRoster";
import type { WorkerId, WorkerInfo, WorkerStatus } from "../types/core";
import "../agents/agents.css";

/** The longest name a tab shows before it ends in an ellipsis. */
const MAX_TAB_NAME = 18;

const MARK: Record<WorkerStatus, string> = {
  working: "●",
  waiting_approval: "◐",
  parked: "?",
  done: "✓",
  blocked: "!",
  failed: "!",
  stopped: "■",
};

const WORDS: Record<WorkerStatus, string> = {
  working: "working",
  waiting_approval: "waiting for approval",
  parked: "needs input",
  done: "done",
  blocked: "blocked",
  failed: "failed",
  stopped: "stopped",
};

const shortName = (name: string): string => {
  const chars = Array.from(name);
  return chars.length > MAX_TAB_NAME ? `${chars.slice(0, MAX_TAB_NAME - 1).join("")}…` : name;
};

interface CardProps {
  worker: WorkerInfo;
  onDismiss: (id: WorkerId) => void;
}

function WorkerCard({ worker, onDismiss }: CardProps): JSX.Element {
  const live = isLive(worker.status);
  return (
    <section
      className="agents-card"
      role="dialog"
      aria-label={worker.name}
    >
      <h2 className="agents-card-title">
        {worker.name} · {WORDS[worker.status]}
      </h2>
      <p className="agents-brief">
        <span className="agents-label">Brief:</span> {worker.brief}
      </p>
      {worker.tasks.length > 0 && (
        <ul className="agents-tasks">
          {worker.tasks.map((task, index) => (
            <li key={`${index}-${task.text}`}>
              <label>
                <input type="checkbox" checked={task.done} readOnly disabled /> {task.text}
              </label>
            </li>
          ))}
        </ul>
      )}
      <div className="agents-card-actions">
        {live ? (
          <button type="button" onClick={() => void stopWorker(worker.id)}>
            Stop
          </button>
        ) : (
          <button type="button" onClick={() => onDismiss(worker.id)}>
            Dismiss
          </button>
        )}
      </div>
    </section>
  );
}

/**
 * The worker tabs: one tab per worker in the top-left corner, a card with
 * its brief, tasks and Stop or Dismiss, and Stop all. Rust shows the window
 * when a worker starts; the page hides it again once none is left.
 */
export default function Agents(): JSX.Element {
  const { roster, loaded, dismiss } = useWorkerRoster();
  const [open, setOpen] = useState<WorkerId | null>(null);
  const strip = useRef<HTMLDivElement>(null);
  const reportedEmpty = useRef(false);
  const root = useRef<HTMLDivElement>(null);
  // A click-through window gets no pointer events: poll the cursor instead.
  useTabsClickThrough(root);

  useEffect(() => {
    document.documentElement.classList.add("agents-window");
  }, []);

  useEffect(() => {
    if (!loaded) return;
    if (roster.length === 0) {
      if (!reportedEmpty.current) {
        reportedEmpty.current = true;
        void agentsRosterEmpty();
      }
    } else {
      reportedEmpty.current = false;
    }
  }, [loaded, roster.length]);

  // Rust needs each tab's rectangle to tell a circle around a tab apart
  // from a circle around the screen: report it after every layout change.
  useEffect(() => {
    const el = root.current;
    if (el === null) return undefined;
    const scroller = strip.current ?? undefined;
    const report = () => void agentsTabRects(collectTabRects(el, scroller)).catch(() => {});
    report();
    // A scrolled strip moves its tabs without resizing anything.
    scroller?.addEventListener("scroll", report, { passive: true });
    const stopScroll = () => scroller?.removeEventListener("scroll", report);
    if (typeof ResizeObserver === "undefined") return stopScroll;
    const observer = new ResizeObserver(report);
    observer.observe(el);
    return () => {
      observer.disconnect();
      stopScroll();
    };
  }, [roster, open]);

  const openWorker = roster.find((worker) => worker.id === open) ?? null;

  const close = useCallback(() => {
    setOpen(null);
  }, []);

  useEffect(() => {
    if (open === null) return undefined;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open, close]);

  // A worker that went away takes its card with it.
  useEffect(() => {
    if (open !== null && openWorker === null) close();
  }, [open, openWorker, close]);

  const onDismiss = (id: WorkerId) => {
    void dismiss(id).then(
      () => {
        close();
      },
      () => {},
    );
  };

  const live = roster.filter((worker) => isLive(worker.status)).length;

  return (
    <div className="agents" ref={root}>
      <div className="agents-strip" role="tablist" aria-label="Background workers" ref={strip}>
        {roster.map((worker) => (
          <button
            key={worker.id}
            type="button"
            role="tab"
            className="agents-tab"
            data-worker-id={worker.id}
            data-status={worker.status}
            aria-selected={open === worker.id}
            title={worker.name}
            onClick={() => (open === worker.id ? close() : setOpen(worker.id))}
          >
            <span className="agents-mark" role="img" aria-label={WORDS[worker.status]}>
              {MARK[worker.status]}
            </span>
            <span className="agents-name">{shortName(worker.name)}</span>
          </button>
        ))}
        {live >= 2 && (
          <button
            type="button"
            className="agents-stop-all"
            onClick={() => void stopAllWorkers()}
          >
            Stop all
          </button>
        )}
      </div>
      {openWorker && <WorkerCard worker={openWorker} onDismiss={onDismiss} />}
    </div>
  );
}
