import type { JSX } from "react";
import { MODEL_SIZES, ModelDownload } from "@/components/ModelDownload";
import { Button } from "@/components/ui/button";
import type { ModelStatus, VoiceStatus } from "../../bridge/coreCommands";
import type { ModelId } from "../../types/core";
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

interface VoiceSetupProps {
  voice: VoiceStatus;
  onDownload: (model: ModelId) => void;
  onCancel: () => void;
  onDecline: () => void;
}

/** Where the voice model stands. It downloads by itself on a first launch. */
function VoiceSetup({ voice, onDownload, onCancel, onDecline }: VoiceSetupProps): JSX.Element {
  const models: { model: ModelId; status: ModelStatus }[] = [
    ...(voice.nano ? [{ model: "cohere_nano" as const, status: voice.nano }] : []),
    { model: "base_en_q5", status: voice.base },
    { model: "small_en_q5", status: voice.small },
  ];
  // Voice input may have started a model other than the saved one.
  const running = models.find(({ status }) => status.downloading);
  const { model, status } =
    running ??
    models.find((each) => each.status.error) ??
    models.find((each) => each.model === voice.config.model) ??
    models[0];
  const size = MODEL_SIZES[model];
  const start = (): void => onDownload(model);
  const download = (
    <ModelDownload size={size} status={status} onStart={start} onCancel={onCancel} />
  );
  if (running)
    return (
      <>
        <p>Downloading the voice model ({size}). You can type to Hamnava until it's ready.</p>
        {download}
      </>
    );
  if (voice.inUse) return <p>Voice is ready.</p>;
  if (voice.askFirst)
    return (
      <>
        <p>
          Hamnava needs a voice model ({size}). You're on a metered connection, so it hasn't started.
        </p>
        <div className="flex gap-2">
          <Button type="button" variant="outline" size="sm" onClick={start}>
            Download now
          </Button>
          <Button type="button" variant="ghost" size="sm" onClick={onDecline}>
            Not now
          </Button>
        </div>
      </>
    );
  if (status.error) return download;
  return <p>Voice needs a model. You can download it any time under Voice input.</p>;
}

interface Props extends Omit<VoiceSetupProps, "voice"> {
  hotkeys: Hotkeys | null;
  voice: VoiceStatus | null;
  onDismiss: () => void;
}

/** First-run steps, shown above the provider choice until dismissed. */
export function Welcome({
  hotkeys,
  voice,
  onDownload,
  onCancel,
  onDecline,
  onDismiss,
}: Props): JSX.Element {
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
      {voice && (
        <div className="mt-3 space-y-2 text-[13px]">
          <VoiceSetup voice={voice} onDownload={onDownload} onCancel={onCancel} onDecline={onDecline} />
        </div>
      )}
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
