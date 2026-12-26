import type { JSX } from "react";
import { Button } from "@/components/ui/button";
import type { Hotkeys } from "./PetSection";

const KEY = "hamnava.welcomed";

/** Whether the first-run card was dismissed. Unreadable storage counts as
 * dismissed, so a blocked store never reopens Settings on every launch. */
export function welcomed(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return true;
  }
}

export function markWelcomed(): void {
  try {
    localStorage.setItem(KEY, "1");
  } catch {
    // Storage blocked: the card simply shows again next time.
  }
}

function keyOf(status: Hotkeys["chat"] | undefined): string {
  return status?.active ? status.accelerator : "its hotkey (set it under Pet)";
}

/** First-run steps, shown above the provider choice until dismissed. */
export function Welcome({
  hotkeys,
  onDismiss,
}: {
  hotkeys: Hotkeys | null;
  onDismiss: () => void;
}): JSX.Element {
  return (
    <section
      aria-labelledby="welcome-heading"
      className="mb-8 rounded-2xl bg-card px-5 py-4"
    >
      <h2 id="welcome-heading" className="text-[15px] font-semibold">
        Welcome to Hamnava
      </h2>
      <ol className="mt-3 list-decimal space-y-1.5 pl-5 text-[13px] text-muted-foreground">
        <li>
          <span className="text-foreground">Connect a model below.</span> Pick a
          provider, follow its link to get a key, paste it and save. Keys stay
          in your system keychain.
        </li>
        <li>
          <span className="text-foreground">Ask:</span> press{" "}
          <kbd className="font-mono text-foreground">{keyOf(hotkeys?.snip)}</kbd>,
          circle part of the screen and speak or type your question. Hamnava
          answers and points right at things.
        </li>
        <li>
          <span className="text-foreground">Agent:</span> press{" "}
          <kbd className="font-mono text-foreground">{keyOf(hotkeys?.chat)}</kbd>{" "}
          and tell it what to do on your desktop. It asks before risky actions.
        </li>
      </ol>
      <p className="mt-3 text-[13px] text-muted-foreground">
        Hamnava sends anonymous usage and error reports so we can fix problems.
        They never include your prompts, screen or files. Turn them off any time
        under Privacy.
      </p>
      <Button type="button" size="sm" className="mt-4" onClick={onDismiss}>
        Got it
      </Button>
    </section>
  );
}
