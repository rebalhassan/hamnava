// @vitest-environment jsdom
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Turnstile } from "./Turnstile";

afterEach(() => { cleanup(); delete window.turnstile; vi.unstubAllEnvs(); });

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
