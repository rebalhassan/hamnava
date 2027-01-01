// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  handlers: new Map<string, (e: { payload: unknown }) => void>(),
  invoke: vi.fn(() => Promise.resolve(undefined)),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (e: { payload: unknown }) => void) => {
    tauri.handlers.set(name, handler);
    return Promise.resolve(() => {});
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setSize: () => Promise.resolve() }),
  LogicalSize: class {},
}));
import { Permission } from "./Permission";
afterEach(cleanup);

const notice = (n: object) =>
  act(() => tauri.handlers.get("notch-notice")!({ payload: { error: null, disclosure: null, speaking: null, ...n } }));

it("shows an error until OK, and stops speech from the notch", async () => {
  render(<Permission />);
  await act(async () => {});
  notice({ error: "Model unreachable", speaking: "Speaking" });
  expect(screen.getByRole("alert").textContent).toContain("Model unreachable");
  fireEvent.click(screen.getByRole("button", { name: "OK" }));
  expect(tauri.invoke).toHaveBeenCalledWith("notch_reply", { reply: "dismiss" });
  fireEvent.click(screen.getByRole("button", { name: "Stop speech" }));
  expect(tauri.invoke).toHaveBeenCalledWith("notch_reply", { reply: "stop_speech" });
});

it("asks before sending to a cloud provider", async () => {
  render(<Permission />);
  await act(async () => {});
  notice({ disclosure: "Anthropic" });
  expect(screen.getByText(/goes to Anthropic/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  expect(tauri.invoke).toHaveBeenCalledWith("notch_reply", { reply: "send" });
});

it("asks the agent's question and sends the typed answer", async () => {
  render(<Permission />);
  await act(async () => {});
  act(() => tauri.handlers.get("core-event")!({ payload: { QuestionAsked: { action_id: "q1", question: "Which colour?" } } }));
  expect(screen.getByText("Which colour?")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Your answer"), { target: { value: "blue" } });
  fireEvent.click(screen.getByRole("button", { name: "Answer" }));
  expect(tauri.invoke).toHaveBeenCalledWith("answer_question", { actionId: "q1", answer: "blue" });
  act(() => tauri.handlers.get("notch-confirm-clear")!({ payload: null }));
  expect(screen.queryByText("Which colour?")).toBeNull();
});

it("lists the planned steps of a confirm request", async () => {
  render(<Permission />);
  await act(async () => {});
  act(() => tauri.handlers.get("core-event")!({ payload: { ConfirmRequested: {
    action_id: "a1", summary: "Press Save", risk: "medium", steps: ["Press Save", "Press Close"],
  } } }));
  expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual(["Press Save", "Press Close"]);
});
