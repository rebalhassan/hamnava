import { useEffect, useRef, useState, type JSX } from "react";
import { Button } from "@/components/ui/button";
import { accountBrowserCheck } from "../bridge/accountCommands";

interface TurnstileApi {
  render(el: HTMLElement, options: Record<string, unknown>): string;
  remove(id: string): void;
}
declare global {
  interface Window { turnstile?: TurnstileApi }
}

const SCRIPT = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
/** Cloudflare's tokens last 5 minutes; ask again a little earlier. */
const TOKEN_LIFE_MS = 270_000;
let loading: Promise<void> | null = null;

function load(): Promise<void> {
  loading ??= new Promise((resolve, reject) => {
    const tag = document.createElement("script");
    tag.src = SCRIPT;
    tag.async = true;
    tag.onload = () => resolve();
    tag.onerror = () => { loading = null; reject(new Error("captcha failed to load")); };
    document.head.append(tag);
  });
  return loading;
}

/** Cloudflare rejects the check inside the macOS app, though the same Mac
 * passes it in a browser. So there, only the browser is offered. */
const browserOnly = (): boolean => /Macintosh/.test(navigator.userAgent);

/** Cloudflare Turnstile challenge, here or in the user's browser; reports a
 * one-time token or null. */
export function Turnstile({ onToken }: { onToken: (token: string | null) => void }): JSX.Element {
  const host = useRef<HTMLDivElement>(null);
  const callback = useRef(onToken);
  callback.current = onToken;
  /** Once the browser check starts, the box here no longer decides. */
  const browser = useRef(false);
  const mounted = useRef(true);
  const expiry = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    mounted.current = true;
    const report = (token: string | null): void => {
      if (!browser.current) callback.current(token);
    };
    let id: string | null = null;
    let cancelled = false;
    if (!browserOnly()) load().then(() => {
      if (cancelled || !host.current || !window.turnstile) return;
      id = window.turnstile.render(host.current, {
        sitekey: import.meta.env.VITE_TURNSTILE_SITE_KEY,
        callback: (token: string) => { if (!browser.current) setNote(null); report(token); },
        "expired-callback": () => report(null),
        "error-callback": (code: unknown) => {
          report(null);
          if (!browser.current) setNote(`Cloudflare couldn't verify this window (code ${String(code)}). Use your browser instead.`);
          return true;
        },
      });
    }).catch(() => {
      if (cancelled) return;
      report(null);
      if (!browser.current) setNote("Couldn't load the Cloudflare check. Use your browser instead.");
    });
    return () => {
      cancelled = true;
      mounted.current = false;
      clearTimeout(expiry.current);
      if (id && window.turnstile) window.turnstile.remove(id);
    };
  }, []);
  const useBrowser = async (): Promise<void> => {
    browser.current = true;
    clearTimeout(expiry.current);
    callback.current(null);
    setNote("Finish the check in your browser, then come back here.");
    try {
      const token = await accountBrowserCheck(import.meta.env.VITE_TURNSTILE_SITE_KEY);
      if (!mounted.current) return;
      callback.current(token);
      setNote("Verified in your browser.");
      expiry.current = setTimeout(() => {
        callback.current(null);
        setNote("The check expired. Verify again.");
      }, TOKEN_LIFE_MS);
    } catch (error) {
      const reason = typeof error === "object" && error !== null && "InvalidInput" in error
        ? String((error as { InvalidInput: unknown }).InvalidInput) : "The browser check failed. Try again.";
      // A second click replaced this attempt, which reports for itself.
      if (mounted.current && reason !== "The browser check was cancelled.") setNote(reason);
    }
  };
  return (
    <div className="space-y-2">
      <div ref={host} />
      <Button type="button" variant={browserOnly() ? "outline" : "ghost"} size="sm" onClick={() => void useBrowser()}>
        Verify in your browser
      </Button>
      {note && <p role="status" className="text-xs text-muted-foreground">{note}</p>}
    </div>
  );
}
