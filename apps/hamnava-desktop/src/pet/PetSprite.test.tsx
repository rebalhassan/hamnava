// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PetSprite } from "./PetSprite";
import type { DragHandlers } from "./usePetDrag";

afterEach(cleanup);
const handlers: DragHandlers = {
  onPointerDown: vi.fn(), onPointerMove: vi.fn(), onPointerUp: vi.fn(),
  onPointerCancel: vi.fn(), onLostPointerCapture: vi.fn(),
};

it.each([
  ["listening", -20], ["thinking", -40], ["working", -60], ["speaking", -80],
] as const)("changes to %s without changing the draggable viewport", (pose, offset) => {
  const { container, rerender } = render(<PetSprite handlers={handlers} pose="idle" />);
  const viewport = container.querySelector(".pet-sprite")!;
  const img = container.querySelector("img")!;
  expect(img.getAttribute("src")).toBe("/pet/states.png");
  expect(img.style.transform).toBe("translateX(0%)");
  rerender(<PetSprite handlers={handlers} pose={pose} />);
  expect(container.querySelector(".pet-sprite")).toBe(viewport);
  expect(img.style.transform).toBe(`translateX(${offset}%)`);
  expect(img.draggable).toBe(false);
  fireEvent.pointerDown(viewport);
  expect(handlers.onPointerDown).toHaveBeenCalled();
});

it("falls back to idle art on sheet failure, then to the placeholder if idle also fails", () => {
  const { container, rerender } = render(<PetSprite handlers={handlers} pose="speaking" />);
  fireEvent.error(container.querySelector("img")!);
  expect(container.querySelector("img")!.getAttribute("src")).toBe("/pet/idle.png");
  expect(container.querySelector("img")!.style.transform).toBe("");
  rerender(<PetSprite handlers={handlers} pose="thinking" />);
  expect(container.querySelector("img")!.getAttribute("src")).toBe("/pet/idle.png");
  fireEvent.error(container.querySelector("img")!);
  expect(container.querySelector(".pet-sprite-placeholder")).not.toBeNull();
});
