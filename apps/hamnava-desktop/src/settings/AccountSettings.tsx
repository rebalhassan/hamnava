import { useCallback, useEffect, useRef, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  accountSendCode, accountSignOut, accountStatus, accountVerifyCode,
  creditsBalance, creditsDisable, creditsEnable, onCreditsChanged, type AccountView,
} from "../bridge/accountCommands";
import { Turnstile } from "./Turnstile";

const KNOWN_ERRORS = new Set([
  "Starter credits aren't available in this build.", "You're signed out. Sign in again.",
  "That code is wrong or expired.", "Too many attempts. Wait a few minutes and try again.",
  "Hamnava couldn't use your system keychain.", "Couldn't reach your Hamnava account. Try again.",
  "Enter a valid email address.", "Enter the 6-digit code from the email.",
  "Complete the captcha and try again.", "Couldn't save settings.",
  "Turn on starter credits again in Settings.", "Confirm your email, then try again.",
]);
function accountError(message: unknown): string {
  return typeof message === "string" && KNOWN_ERRORS.has(message) ? message : "Something went wrong. Try again.";
}

const check = "size-4 accent-primary";
const dollars = (micros: number) => `$${(micros / 1_000_000).toFixed(2)} left`;

/** Sign-in with an emailed code, and the starter-credits toggle. */
export function AccountSettings({ onChange }: { onChange: () => void }): JSX.Element {
  const [view, setView] = useState<AccountView | null>(null);
  const [balance, setBalance] = useState<number | null>(null);
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [captchaRevision, setCaptchaRevision] = useState(0);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const [captcha, setCaptcha] = useState<string | null>(null);
  const [codeSent, setCodeSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    let next = await accountStatus();
    let remaining: number | null = null;
    if (next.email) {
      try { remaining = await creditsBalance(); }
      catch { next = await accountStatus(); }
    }
    setView(next);
    setBalance(remaining);
  }, []);
  useEffect(() => { void refresh().then(() => onChangeRef.current()).catch(() => setError("Something went wrong. Try again.")); }, [refresh]);
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void onCreditsChanged(() => { void refresh().then(() => onChangeRef.current()).catch(() => {}); })
      .then((stop) => { if (active) unlisten = stop; else stop(); })
      .catch(() => {});
    return () => { active = false; unlisten?.(); };
  }, [refresh]);

  const run = async (work: () => Promise<unknown>, changed = false) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      await refresh();
      if (changed) onChangeRef.current();
    } catch (e) {
      // Rust returns curated strings; anything else is not shown.
      setError(typeof e === "object" && e !== null && "InvalidInput" in e ? accountError((e as { InvalidInput: unknown }).InvalidInput) : "Something went wrong. Try again.");
    } finally {
      setBusy(false);
    }
  };

  if (!view) return <Section id="account-heading" title="Hamnava account" description="Loading account…">
    {error && <><p role="alert">{error}</p><Button type="button" onClick={() => void refresh().catch(() => setError("Something went wrong. Try again."))}>Try again</Button></>}
  </Section>;

  if (!view.configured) {
    return <Section id="account-heading" title="Hamnava account" description="Starter credits aren't available in this build.">{null}</Section>;
  }
  const signedIn = Boolean(view?.email);

  return (
    <Section id="account-heading" title="Hamnava account" description="Try Hamnava without your own API key. Sign in to use a small amount of free credits.">
      {signedIn ? (
        <Field label="Signed in">
          <span className="text-[13px]">{view?.email}</span>
          <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={() => void run(async () => { await accountSignOut(); setCodeSent(false); setCode(""); }, true)}>Sign out</Button>
        </Field>
      ) : (
        <>
          <Field label="Email" htmlFor="account-email" guide="credits-email">
            <Input id="account-email" type="email" autoComplete="email" value={email} disabled={busy} onChange={(e) => { setEmail(e.target.value); setCodeSent(false); setCode(""); }} />
            <Turnstile key={captchaRevision} onToken={setCaptcha} />
            <Button type="button" variant="outline" size="sm" disabled={busy || !email.trim() || !captcha} onClick={() => void run(async () => { try { await accountSendCode(email, captcha ?? ""); setCodeSent(true); } finally { setCaptcha(null); setCaptchaRevision((n) => n + 1); } })}>Email me a code</Button>
          </Field>
          {codeSent && (
            <Field label="Code" htmlFor="account-code" guide="credits-code" hint="Check your inbox for a 6-digit code.">
              <Input id="account-code" inputMode="numeric" autoComplete="one-time-code" disabled={busy} maxLength={6} value={code} onChange={(e) => setCode(e.target.value)} />
              <Button type="button" size="sm" disabled={busy || !/^\d{6}$/.test(code.trim())} onClick={() => void run(() => accountVerifyCode(email, code))}>Sign in</Button>
            </Field>
          )}
        </>
      )}
      <Field label="Starter credits" guide={signedIn ? "credits-toggle" : undefined} hint={signedIn ? undefined : "Sign in to use starter credits."}>
        <label className="flex items-center gap-2 text-[13px]">
          <input
            type="checkbox"
            className={check}
            checked={view?.credits_enabled ?? false}
            disabled={!signedIn || busy}
            onChange={(e) => void run(e.target.checked ? creditsEnable : creditsDisable, true)}
          />
          Use starter credits
        </label>
        {balance !== null && signedIn && <span className="text-[13px]">{dollars(balance)}</span>}
      </Field>
      {error && <p role="alert" className="text-[13px] text-destructive">{error}</p>}
    </Section>
  );
}
