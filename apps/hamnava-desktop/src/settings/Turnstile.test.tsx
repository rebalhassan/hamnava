// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Turnstile } from "./Turnstile";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

afterEach(() => { cleanup(); invoke.mockReset(); delete window.turnstile; vi.unstubAllEnvs(); });

it("reports tokens and expiry and removes the widget on unmount", async () => {
  vi.stubEnv("VITE_TURNSTILE_SITE_KEY", "test-key");
  let options: Record<string, unknown> = {};
  const remove = vi.fn();
  window.turnstile = { render: (_element, config) => { options = config; return "widget"; }, remove };
  const onToken = vi.fn();
  const view = render(<Turnstile onToken={onToken} />);
  document.querySelector<HTMLScriptElement>('script[src*="challenges.cloudflare.com"]')?.dispatchEvent(new Event("load"));
  await waitFor(() => expect(options.sitekey).toBe("test-key"));
  (options.callback as (token: string) => void)("one-time-token");
  expect(onToken).toHaveBeenLastCalledWith("one-time-token");
  (options["expired-callback"] as () => void)();
  expect(onToken).toHaveBeenLastCalledWith(null);
  view.unmount();
  expect(remove).toHaveBeenCalledWith("widget");
});

function fakeWidget(): Record<string, (value?: string) => unknown> {
  const options: Record<string, (value?: string) => unknown> = {};
  vi.stubEnv("VITE_TURNSTILE_SITE_KEY", "test-key");
  window.turnstile = { render: (_element, config) => { Object.assign(options, config); return "widget"; }, remove: vi.fn() };
  return options;
}

it("shows Cloudflare's error code", async () => {
  const options = fakeWidget();
  const onToken = vi.fn();
  render(<Turnstile onToken={onToken} />);
  await waitFor(() => expect(options["error-callback"]).toBeTruthy());
  options["error-callback"]("600010");
  await screen.findByText(/code 600010/);
  expect(onToken).toHaveBeenLastCalledWith(null);
});

it("takes the token from the browser and ignores the box after that", async () => {
  const options = fakeWidget();
  invoke.mockResolvedValue("browser-token");
  const onToken = vi.fn();
  render(<Turnstile onToken={onToken} />);
  await waitFor(() => expect(options["error-callback"]).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Verify in your browser" }));
  await screen.findByText("Verified in your browser");
  expect(invoke).toHaveBeenCalledWith("account_browser_check", { siteKey: "test-key" });
  expect(window.turnstile?.remove).toHaveBeenCalledWith("widget");
  expect(screen.getByRole("button", { name: "Verify in your browser" }).hasAttribute("disabled")).toBe(true);
  options["error-callback"]("600010");
  options["expired-callback"]();
  expect(onToken).toHaveBeenLastCalledWith("browser-token");
});

it("says why the browser check failed", async () => {
  fakeWidget();
  invoke.mockRejectedValue({ InvalidInput: "Couldn't open your browser." });
  render(<Turnstile onToken={vi.fn()} />);
  fireEvent.click(screen.getByRole("button", { name: "Verify in your browser" }));
  await screen.findByText("Couldn't open your browser.");
});

it("offers only the browser on a Mac", async () => {
  const options = fakeWidget();
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
  invoke.mockResolvedValue("browser-token");
  const onToken = vi.fn();
  render(<Turnstile onToken={onToken} />);
  fireEvent.click(screen.getByRole("button", { name: "Verify in your browser" }));
  await screen.findByText("Verified in your browser");
  expect(options["error-callback"]).toBeUndefined();
  expect(onToken).toHaveBeenLastCalledWith("browser-token");
  vi.restoreAllMocks();
});

it("lets people verify again once the browser check expires", async () => {
  fakeWidget();
  invoke.mockResolvedValue("browser-token");
  const onToken = vi.fn();
  render(<Turnstile onToken={onToken} />);
  vi.useFakeTimers();
  try {
    const button = screen.getByRole("button", { name: "Verify in your browser" });
    fireEvent.click(button);
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(button.hasAttribute("disabled")).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(270_000); });
    expect(button.hasAttribute("disabled")).toBe(false);
    expect(screen.queryByText("The check expired. Verify again.")).toBeTruthy();
    expect(onToken).toHaveBeenLastCalledWith(null);
  } finally { vi.useRealTimers(); }
});
