// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ChatBar } from "./ChatBar";
import type { WorkerLabel } from "../types/core";
afterEach(cleanup);
it("keeps the editor above a separate controls row without losing any action", async () => {
  const value = props();
  const record = vi.fn(), snip = vi.fn(), remove = vi.fn();
  render(<ChatBar {...value} onRecord={record} recordAvailable onSnip={snip} snipAvailable snip="data:image/png;base64,test" onRemoveSnip={remove} />);
  const input = screen.getByRole("textbox");
  const editor = input.closest(".chat-bar-editor");
  const controls = document.querySelector(".chat-bar-controls");
  expect(editor).not.toBeNull();
  expect(controls).not.toBeNull();
  expect(editor?.nextElementSibling).toBe(controls);
  for (const name of ["Record voice", "Attach snip", "Send"]) {
    expect(screen.getByRole("button", { name }).closest(".chat-bar-controls")).toBe(controls);
  }
  expect(screen.getByAltText("Snip attached").closest(".chat-bar-editor")).toBe(editor);
  fireEvent.click(screen.getByRole("button", { name: "Record voice" }));
  fireEvent.click(screen.getByRole("button", { name: "Attach snip" }));
  fireEvent.click(screen.getByRole("button", { name: "Remove snip" }));
  expect(record).toHaveBeenCalledTimes(1);
  expect(snip).toHaveBeenCalledTimes(1);
  expect(remove).toHaveBeenCalledTimes(1);
  expect(value.onSubmit).not.toHaveBeenCalled();
  await act(async () => fireEvent.submit(input.closest("form") as HTMLFormElement));
  expect(value.onSubmit).toHaveBeenCalledTimes(1);
});

it("records without submitting or replacing the draft", () => {
  const value = props(); const record = vi.fn();
  render(<ChatBar {...value} onRecord={record} recordAvailable />);
  fireEvent.click(screen.getByRole("button", { name: "Record voice" }));
  expect(record).toHaveBeenCalledTimes(1);
  expect(value.onSubmit).not.toHaveBeenCalled();
  expect(value.onTextChange).not.toHaveBeenCalled();
});
it.each(["disabled", "snipping", "disclosure"] as const)("disables inline recording during %s", (flag) => {
  const record = vi.fn();
  render(<ChatBar {...props()} {...{ [flag]: true }} onRecord={record} recordAvailable />);
  const button = screen.getByRole("button", { name: "Record voice" }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  fireEvent.click(button); expect(record).not.toHaveBeenCalled();
});
it("replaces Send with an enabled square Stop while busy, even with an empty draft", async () => {
  const value = props();
  const onStop = vi.fn(async () => {});
  const { rerender } = render(<ChatBar {...value} text="" disabled canStop onStop={onStop} />);
  const stop = screen.getByRole("button", { name: "Stop response" });
  expect(stop.textContent).toBe("■");
  expect(stop.hasAttribute("disabled")).toBe(false);
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  fireEvent.click(stop);
  expect(onStop).toHaveBeenCalledTimes(1);
  expect(value.onSubmit).not.toHaveBeenCalled();
  rerender(<ChatBar {...value} disabled={false} canStop={false} onStop={onStop} />);
  expect(screen.getByRole("button", { name: "Send" }).textContent).toBe("↑");
});

const props = () => ({
  disabled: false,
  text: "reviewed text",
  onTextChange: vi.fn(),
  onSubmit: vi.fn(async () => {}),
  snip: null,
  onRemoveSnip: vi.fn(),
});
it("does not submit while an IME composition is active", () => {
  const value = props();
  render(<ChatBar {...value} />);
  const input = screen.getByRole("textbox");
  fireEvent.compositionStart(input);
  fireEvent.submit(input.closest("form") as HTMLFormElement);
  expect(value.onSubmit).not.toHaveBeenCalled();
});
it("prevents duplicate Enter before the first send resolves", async () => {
  const value = props();
  let resolve!: () => void;
  value.onSubmit.mockReturnValue(
    new Promise<void>((r) => {
      resolve = r;
    }),
  );
  render(<ChatBar {...value} />);
  const form = screen.getByRole("textbox").closest("form") as HTMLFormElement;
  fireEvent.submit(form);
  fireEvent.submit(form);
  expect(value.onSubmit).toHaveBeenCalledTimes(1);
  await act(async () => {
    resolve();
  });
});
it("never clears the controlled draft on a send error", async () => {
  const value = props();
  value.onSubmit.mockRejectedValue(new Error("offline"));
  render(<ChatBar {...value} />);
  await act(async () => {
    fireEvent.submit(
      screen.getByRole("textbox").closest("form") as HTMLFormElement,
    );
  });
  expect(value.onTextChange).not.toHaveBeenCalled();
  expect((screen.getByRole("textbox") as HTMLInputElement).value).toBe(
    "reviewed text",
  );
});
it("does not focus the editor while snipping", () => {
  render(<ChatBar {...props()} snipping />);
  expect(document.activeElement).not.toBe(screen.getByRole("textbox"));
});
it("has no agent toggle: the bar always talks to the agent", () => {
  render(<ChatBar {...props()} />);
  expect(screen.queryByRole("button", { name: /agent mode/i })).toBeNull();
  expect((screen.getByLabelText("Message") as HTMLInputElement).placeholder).toBe("Tell Hamnava what to do…");
});
it("expands to a multi-line editor where Enter is a newline and Ctrl+Enter sends", async () => {
  const value = props();
  render(<ChatBar {...value} text="draft" />);
  expect(screen.getByRole("textbox").tagName).toBe("INPUT");
  fireEvent.click(screen.getByRole("button", { name: "Expand editor" }));
  const editor = screen.getByRole("textbox");
  expect(editor.tagName).toBe("TEXTAREA");
  expect((editor as HTMLTextAreaElement).value).toBe("draft");
  fireEvent.keyDown(editor, { key: "Enter" });
  expect(value.onSubmit).not.toHaveBeenCalled();
  await act(async () => fireEvent.keyDown(editor, { key: "Enter", ctrlKey: true }));
  expect(value.onSubmit).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Collapse editor" }));
  expect(screen.getByRole("textbox").tagName).toBe("INPUT");
});

const circledWorkers: WorkerLabel[] = [
  { id: "w1", name: "Email to Sam" },
  { id: "w2", name: "Tidy downloads" },
];
it("shows a chip naming the circled workers", () => {
  render(<ChatBar {...props()} circled={circledWorkers} onRemoveCircled={vi.fn()} />);
  expect(screen.getByText("→ Email to Sam, Tidy downloads")).not.toBeNull();
});
it("calls onRemoveCircled from the chip's remove button", () => {
  const remove = vi.fn();
  render(<ChatBar {...props()} circled={circledWorkers} onRemoveCircled={remove} />);
  fireEvent.click(screen.getByRole("button", { name: "Remove circled workers" }));
  expect(remove).toHaveBeenCalledTimes(1);
});
it("shows no snip image for circled workers when no snip is attached", () => {
  render(<ChatBar {...props()} snip={null} circled={circledWorkers} onRemoveCircled={vi.fn()} />);
  expect(screen.queryByAltText("Snip attached")).toBeNull();
});
it("shows no circled chip for an empty list", () => {
  render(<ChatBar {...props()} circled={[]} onRemoveCircled={vi.fn()} />);
  expect(screen.queryByText(/^→/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove circled workers" })).toBeNull();
});
