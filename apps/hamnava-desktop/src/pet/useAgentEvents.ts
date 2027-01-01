import { useEffect, useState } from "react";
import { onCoreEvent } from "../bridge/coreEvents";
import type { CoreEvent, RiskLevel, SessionState, ConfirmDetails, WorkerLabel } from "../types/core";

export interface PendingConfirm {
  actionId: string;
  summary: string;
  risk: RiskLevel;
  details?: ConfirmDetails | null;
  computerUse?: boolean;
  /** The planned steps in plain words, absent when none were sent. */
  steps?: string[];
  /** The background worker asking, absent for the main agent. */
  worker?: WorkerLabel;
}

export interface AgentEvents {
  /** Latest state from the actor's core-event broadcast, shared with the sprite. */
  sessionState: SessionState;
  /** True from entry into an agent state until the run pauses, finishes or the
   * session returns to idle. */
  active: boolean;
  /** The confirm-class action waiting on the user, if any. */
  pendingConfirm: PendingConfirm | null;
  pendingQuestion: { actionId: string; question: string } | null;
}

const agentSubState = (state: SessionState): string | null =>
  typeof state === "object" ? state.agent : null;

/** Follows the agent's events for the confirm card and the driving banner. */
export function useAgentEvents(): AgentEvents {
  const [sessionState, setSessionState] = useState<SessionState>("idle");
  const [active, setActive] = useState(false);
  const [pendingQuestion, setPendingQuestion] = useState<AgentEvents["pendingQuestion"]>(null);
  const [pendingConfirm, setPendingConfirm] = useState<PendingConfirm | null>(
    null,
  );

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void onCoreEvent((event: CoreEvent) => {
      if ("ResponseComplete" in event || "Failed" in event) {
        setSessionState("idle");
      }
      if ("QuestionAsked" in event) {
        setPendingQuestion({ actionId: event.QuestionAsked.action_id, question: event.QuestionAsked.question });
      } else if ("ConfirmRequested" in event) {
        const { action_id, summary, risk, details, computer_use, worker, steps } = event.ConfirmRequested;
        setPendingConfirm({
          actionId: action_id,
          summary,
          risk,
          ...(details ? { details } : {}),
          computerUse: computer_use ?? false,
          ...(worker ? { worker } : {}),
          ...(steps?.length ? { steps } : {}),
        });
      } else if ("WorkerStatusChanged" in event || "WorkerEnded" in event) {
        // A worker card shows while the session is idle, so no state change
        // clears it: the worker moving on (answered, stopped, ended) does.
        const { id, status } =
          "WorkerStatusChanged" in event
            ? event.WorkerStatusChanged
            : { id: event.WorkerEnded.id, status: null };
        if (status !== "waiting_approval") {
          setPendingConfirm((card) =>
            card?.worker?.id === id ? null : card,
          );
        }
      } else if ("AgentStep" in event) {
        setActive(true);
      } else if ("StateChanged" in event) {
        const { to } = event.StateChanged;
        setSessionState(to);
        const sub = agentSubState(to);
        if (sub !== "awaiting_answer") setPendingQuestion(null);
        if (sub === null) {
          // Left the agent sub-machine altogether (idle, abort, ...).
          setActive(false);
          setPendingConfirm(null);
        } else if (sub === "paused" || sub === "done") {
          setActive(false);
          setPendingConfirm(null);
        } else {
          setActive(true);
          if (sub === "executing") {
            // The pending card was answered.
            setPendingConfirm(null);
          }
        }
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  return { sessionState, active, pendingConfirm, pendingQuestion };
}
