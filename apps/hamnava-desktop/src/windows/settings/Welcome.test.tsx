// @vitest-environment jsdom
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { Welcome, markWelcomed, welcomed } from "./Welcome";

beforeEach(() => localStorage.clear());

it("shows the user's real hotkeys and remembers dismissal", () => {
  let dismissed = false;
  const key = (accelerator: string, active = true) => ({ accelerator, active, error: null });
  render(
    <Welcome
      hotkeys={{ chat: key("Ctrl+Space"), snip: key("Ctrl+Shift+A"), voice: key("F9"), abort: key("Esc") }}
      onDismiss={() => {
        markWelcomed();
        dismissed = true;
      }}
    />,
  );
  expect(screen.getByText("Ctrl+Shift+A")).toBeTruthy();
  expect(screen.getByText("Ctrl+Space")).toBeTruthy();
  expect(welcomed()).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Got it" }));
  expect(dismissed && welcomed()).toBe(true);
});
