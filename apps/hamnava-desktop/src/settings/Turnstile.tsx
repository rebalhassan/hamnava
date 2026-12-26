import { useEffect, useRef, type JSX } from "react";

interface TurnstileApi {
  render(el: HTMLElement, options: Record<string, unknown>): string;
  remove(id: string): void;
}
declare global {
  interface Window { turnstile?: TurnstileApi }
}

const SCRIPT = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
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

/** Cloudflare Turnstile challenge; reports a one-time token or null. */
export function Turnstile({ onToken }: { onToken: (token: string | null) => void }): JSX.Element {
  const host = useRef<HTMLDivElement>(null);
  const callback = useRef(onToken);
  callback.current = onToken;
  useEffect(() => {
    let id: string | null = null;
    let cancelled = false;
    load().then(() => {
      if (cancelled || !host.current || !window.turnstile) return;
      id = window.turnstile.render(host.current, {
        sitekey: import.meta.env.VITE_TURNSTILE_SITE_KEY,
        callback: (token: string) => callback.current(token),
        "expired-callback": () => callback.current(null),
        "error-callback": () => callback.current(null),
      });
    }).catch(() => { if (!cancelled) callback.current(null); });
    return () => {
      cancelled = true;
      if (id && window.turnstile) window.turnstile.remove(id);
    };
  }, []);
  return <div ref={host} />;
}
