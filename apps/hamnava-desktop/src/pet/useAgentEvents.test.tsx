// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CoreEvent } from "../types/core";
import { useAgentEvents } from "./useAgentEvents";

let subscribed = false;
let emit: (event: CoreEvent) => void = () => {};
vi.mock("../bridge/coreEvents", () => ({
  onCoreEvent: vi.fn(async (handler: (event: CoreEvent) => void) => {
    emit = handler;
    subscribed = true;
    return () => {};
  }),
}));

afterEach(cleanup);
beforeEach(() => {
  emit = () => {};
  subscribed = false;
});

const step: CoreEvent = {
  AgentStep: { step: 1, tool: "observe", outcome: "success" },
};
const confirm: CoreEvent = {
  ConfirmRequested: { action_id: "a1", summary: "Type hello", risk: "medium" },
};

async function mounted() {
  const hook = renderHook(useAgentEvents);
  await waitFor(() => expect(subscribed).toBe(true));
  await act(async () => {});
  return hook;
}

it("starts with no agent run and nothing to confirm", async () => {
  const { result } = await mounted();
  expect(result.current.active).toBe(false);
  expect(result.current.pendingConfirm).toBeNull();
});

it("an agent step marks the agent as driving", async () => {
  const { result } = await mounted();
  act(() => emit(step));
  expect(result.current.active).toBe(true);
});

it("a confirm request surfaces its action id, summary and risk", async () => {
  const { result } = await mounted();
  act(() => emit(confirm));
  expect(result.current.pendingConfirm).toEqual({
    actionId: "a1",
    summary: "Type hello",
    risk: "medium",
    computerUse: false,
  });
});

it("resolving back to idle clears the banner and any pending card", async () => {
  const { result } = await mounted();
  act(() => emit(step));
  act(() => emit(confirm));
  act(() => emit({ StateChanged: { from: { agent: "executing" }, to: "idle" } }));
  expect(result.current.active).toBe(false);
  expect(result.current.pendingConfirm).toBeNull();
});

it.each(["paused", "done"])("the agent entering %s ends the driving banner", async (sub) => {
  const { result } = await mounted();
  act(() => emit(step));
  act(() => emit({ StateChanged: { from: { agent: "executing" }, to: { agent: sub } } }));
  expect(result.current.active).toBe(false);
});

it("moving on within the agent loop keeps the banner and the card", async () => {
  const { result } = await mounted();
  act(() => emit(step));
  act(() => emit(confirm));
  act(() =>
    emit({ StateChanged: { from: { agent: "observing" }, to: { agent: "awaiting_confirm" } } }),
  );
  expect(result.current.active).toBe(true);
  expect(result.current.pendingConfirm).not.toBeNull();
});

it("a decided confirm clears the card when the loop resumes executing", async () => {
  const { result } = await mounted();
  act(() => emit(confirm));
  act(() =>
    emit({ StateChanged: { from: { agent: "awaiting_confirm" }, to: { agent: "executing" } } }),
  );
  expect(result.current.pendingConfirm).toBeNull();
});

it("exposes the actor broadcast state independently of the driving banner", async () => {
  const { result } = await mounted();
  expect(result.current.sessionState).toBe("idle");
  for (const to of ["preparing", "inferring", "responding", { agent: "planning" }, { agent: "executing" }, { agent: "awaiting_confirm" }, { agent: "done" }, "idle"]) {
    act(() => emit({ StateChanged: { from: "idle", to } }));
    expect(result.current.sessionState).toEqual(to);
  }
});

it("terminal events reset the sprite state even before the idle transition", async () => {
  const { result } = await mounted();
  for (const terminal of [{ ResponseComplete: { message_id: "m", usage: null } }, { Failed: { user_message: "Failed", kind: "test", correlation_id: "c" } }] as CoreEvent[]) {
    act(() => emit({ StateChanged: { from: "idle", to: { agent: "executing" } } }));
    act(() => emit(terminal));
    expect(result.current.sessionState).toBe("idle");
  }
});

const workerConfirm = (id: string): CoreEvent => ({
  ConfirmRequested: {
    action_id: "w-a1",
    summary: "Send the email",
    risk: "medium",
    worker: { id, name: "Mailer" },
  },
});

it.each(["working", "parked", "done", "blocked", "stopped", "failed"] as const)(
  "a worker's card is cleared when that worker moves to %s",
  async (status) => {
    const { result } = await mounted();
    act(() => emit(workerConfirm("w1")));
    expect(result.current.pendingConfirm).not.toBeNull();
    act(() => emit({ WorkerStatusChanged: { id: "w1", status } }));
    expect(result.current.pendingConfirm).toBeNull();
  },
);

it("a worker's card stays while that worker is still waiting for approval", async () => {
  const { result } = await mounted();
  act(() => emit(workerConfirm("w1")));
  act(() => emit({ WorkerStatusChanged: { id: "w1", status: "waiting_approval" } }));
  expect(result.current.pendingConfirm).not.toBeNull();
});

it("a worker's card is cleared when that worker ends", async () => {
  const { result } = await mounted();
  act(() => emit(workerConfirm("w1")));
  act(() => emit({ WorkerEnded: { id: "w1", name: "Helper", status: "stopped", summary: "Stopped." } }));
  expect(result.current.pendingConfirm).toBeNull();
});

it("another worker's events leave a worker's card alone", async () => {
  const { result } = await mounted();
  act(() => emit(workerConfirm("w1")));
  act(() => emit({ WorkerStatusChanged: { id: "w2", status: "working" } }));
  act(() => emit({ WorkerEnded: { id: "w2", name: "Helper", status: "done", summary: "Done." } }));
  expect(result.current.pendingConfirm).not.toBeNull();
});

it("worker events leave the main agent's card alone", async () => {
  const { result } = await mounted();
  act(() => emit(confirm));
  act(() => emit({ WorkerStatusChanged: { id: "w1", status: "working" } }));
  act(() => emit({ WorkerEnded: { id: "w1", name: "Helper", status: "done", summary: "Done." } }));
  expect(result.current.pendingConfirm).toEqual({
    actionId: "a1",
    summary: "Type hello",
    risk: "medium",
    computerUse: false,
  });
});

it("a confirm request carries its planned steps", async () => {
  const { result } = await mounted();
  const steps = ["Press Save", "Press Close"];
  act(() => emit({ ConfirmRequested: { action_id: "a1", summary: "Press Save", risk: "medium", steps } }));
  expect(result.current.pendingConfirm?.steps).toEqual(steps);
});
