// @vitest-environment jsdom
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn(async (..._args: unknown[]) => undefined),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, fn: (event: { payload: unknown }) => void) => {
    ipc.handlers.set(name, fn);
    return () => ipc.handlers.delete(name);
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ close: vi.fn() }) }));
import { Snip } from "./Snip";
import snipCapability from "../../src-tauri/capabilities/snip.json";

const commits = () => ipc.invoke.mock.calls.filter(([name]) => name === "snip_commit");
const send = (name: string, payload: unknown = name === "snip-begin" ? { selectionId: 1, held: false } : 1) =>
  act(() => ipc.handlers.get(name)?.({ payload }));
const click = (root: Element) => {
  fireEvent.pointerDown(root, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
  fireEvent.pointerUp(root, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
};

beforeEach(() => {
  ipc.invoke.mockClear();
  ipc.handlers.clear();
  HTMLElement.prototype.setPointerCapture = () => {};
  HTMLCanvasElement.prototype.getContext = () => null;
});
afterEach(cleanup);

it("the snip window may listen for events, or the reused overlay never resets", () => {
  expect(snipCapability.permissions).toEqual(
    expect.arrayContaining(["core:event:allow-listen", "core:event:allow-unlisten"]),
  );
});

it("a second snip on the reused window still commits", async () => {
  const { container } = render(<Snip />);
  const root = container.querySelector(".snip-root")!;
  await vi.waitFor(() => expect(ipc.handlers.has("snip-armed")).toBe(true));
  send("snip-begin");
  send("snip-armed");
  click(root);
  send("snip-begin");
  send("snip-armed");
  click(root);
  await vi.waitFor(() => expect(commits()).toHaveLength(2));
});

it("a commit before the frame is held waits for it instead of being dropped", async () => {
  const { container } = render(<Snip />);
  const root = container.querySelector(".snip-root")!;
  await vi.waitFor(() => expect(ipc.handlers.has("snip-armed")).toBe(true));
  send("snip-begin");
  click(root);
  expect(commits()).toHaveLength(0);
  send("snip-armed");
  await vi.waitFor(() => expect(commits()).toHaveLength(1));
});

it("pressing Ask again with nothing circled sends the whole screen", async () => {
  render(<Snip />);
  await vi.waitFor(() => expect(ipc.handlers.has("snip-finish")).toBe(true));
  send("snip-begin");
  send("snip-armed");
  send("snip-finish");
  await vi.waitFor(() =>
    expect(commits()[0]?.[1]).toEqual({ rect: { x: 0, y: 0, width: 1, height: 1 } }),
  );
});

it("while the Ask key is held, lifting the mouse keeps the circle and letting go of the key sends it", async () => {
  const { container } = render(<Snip />);
  const root = container.querySelector(".snip-root")!;
  await vi.waitFor(() => expect(ipc.handlers.has("snip-tap")).toBe(true));
  send("snip-begin", { selectionId: 1, held: true });
  send("snip-armed");
  fireEvent.pointerDown(root, { button: 0, clientX: 100, clientY: 100, pointerId: 1 });
  fireEvent.pointerMove(root, { clientX: 300, clientY: 250, pointerId: 1 });
  fireEvent.pointerUp(root, { clientX: 300, clientY: 250, pointerId: 1 });
  expect(commits()).toHaveLength(0);
  send("snip-finish");
  await vi.waitFor(() => expect(commits()).toHaveLength(1));
  expect(commits()[0]?.[1]).not.toEqual({ rect: { x: 0, y: 0, width: 1, height: 1 } });
});

it("after a quick tap, lifting the finger keeps the circle until Ask is pressed again", async () => {
  const { container } = render(<Snip />);
  const root = container.querySelector(".snip-root")!;
  await vi.waitFor(() => expect(ipc.handlers.has("snip-tap")).toBe(true));
  send("snip-begin", { selectionId: 1, held: true });
  send("snip-armed");
  send("snip-tap");
  fireEvent.pointerDown(root, { button: 0, clientX: 100, clientY: 100, pointerId: 1 });
  fireEvent.pointerMove(root, { clientX: 300, clientY: 250, pointerId: 1 });
  fireEvent.pointerUp(root, { clientX: 300, clientY: 250, pointerId: 1 });
  expect(commits()).toHaveLength(0);
  send("snip-finish");
  await vi.waitFor(() => expect(commits()).toHaveLength(1));
});

it("after a quick tap, a plain click sends the whole screen", async () => {
  const { container } = render(<Snip />);
  const root = container.querySelector(".snip-root")!;
  await vi.waitFor(() => expect(ipc.handlers.has("snip-tap")).toBe(true));
  send("snip-begin", { selectionId: 1, held: true });
  send("snip-armed");
  send("snip-tap");
  click(root);
  await vi.waitFor(() => expect(commits()).toHaveLength(1));
});
