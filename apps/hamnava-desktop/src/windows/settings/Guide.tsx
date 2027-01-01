import { useEffect, useState, type JSX, type ReactNode } from "react";
import { MODEL_SIZES } from "@/components/ModelDownload";
import { Button } from "@/components/ui/button";
import { accountStatus } from "../../bridge/accountCommands";
import type { VoiceStatus } from "../../bridge/coreCommands";
import { PAGE, type Finished, type Progress, type Stop } from "../../guide/progress";
import { useGuidePointer } from "../../guide/useGuidePointer";
import type { ModelId } from "../../types/core";
import type { Hotkeys } from "./PetSection";

/** Whether the saved provider really answered; `unchecked` where that can't be told without using it. */
export type ModelCheck = { state: "idle" | "checking" | "works" | "unchecked" } | { state: "failed"; line: string; fix: string };

interface Props {
  progress: Progress;
  /** The Settings page on screen. */
  page: string;
  credits: boolean;
  /** A key is typed, or a local model picked, and not saved yet. */
  unsaved: boolean;
  check: ModelCheck;
  voice: VoiceStatus | null;
  hotkeys: Hotkeys | null;
  /** Moves to a stop, ticking off a page on the way. */
  onGo: (stop: Stop, finished?: Finished) => void;
  onChoose: (way: "credits" | "key" | "local") => void;
  onDownload: (model: ModelId) => void;
  onDecline: () => void;
  onFinish: () => void;
}

/** What the pet says at a stop, what it points at, and the ways on. */
interface Scene {
  line: string;
  detail?: string;
  targets?: string[];
  /** Set once the step really works. */
  next?: { label: string; go: () => void };
  extra?: ReactNode;
  later?: { label: string; go: () => void };
}

const WAYS = [
  { way: "credits", title: "Starter credits", hint: "Free to try. Needs your email. Includes the voice." },
  { way: "key", title: "My own API key", hint: "Anthropic, OpenAI, OpenRouter, Gemini and others." },
  { way: "local", title: "A model on this computer", hint: "Through Ollama. Your questions to the model stay here." },
] as const;

const keyFor = (status: Hotkeys["chat"] | undefined, name: string): string =>
  status?.active ? status.accelerator : `the ${name} (set it under Pet)`;

/** The pet walking someone through setup, above the real Settings page it is about. */
export function Guide(props: Props): JSX.Element {
  const { progress, page, onGo, onFinish } = props;
  const { stop } = progress;
  const [creditsOffered, setCreditsOffered] = useState(false);
  useEffect(() => {
    accountStatus().then((status) => setCreditsOffered(status.configured)).catch(() => undefined);
  }, []);

  const away = PAGE[stop] !== null && PAGE[stop] !== page;
  const [speechReady, setSpeechReady] = useState(false);
  const scene = sceneFor(props, creditsOffered, speechReady);
  const found = useGuidePointer(away ? [] : scene.targets ?? []);
  useEffect(() => setSpeechReady(found === "speech-ready"), [found]);

  return (
    <section aria-label="Setup guide" className="shrink-0 border-b bg-card px-8 py-4">
      <div className="max-w-[640px]">
        <div role="status">
          <p className="font-[family-name:var(--font-display)] text-[17px] leading-6 font-semibold">{scene.line}</p>
          {scene.detail && <p className="mt-0.5 text-[13.5px] leading-5 text-muted-foreground">{scene.detail}</p>}
        </div>
        {!away && scene.extra}
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {away ? (
            <Button type="button" size="sm" onClick={() => onGo(stop)}>Back to setup</Button>
          ) : (
            <>
              {scene.next && <Button type="button" size="sm" onClick={scene.next.go}>{scene.next.label}</Button>}
              {scene.later && (
                <Button type="button" variant="outline" size="sm" onClick={scene.later.go}>{scene.later.label}</Button>
              )}
            </>
          )}
          {stop !== "done" && (
            <Button type="button" variant="ghost" size="sm" className="ml-auto" onClick={onFinish}>
              {PAGE[stop] === "pet" ? "End the tour" : "Skip setup"}
            </Button>
          )}
        </div>
      </div>
    </section>
  );
}

function sceneFor(props: Props, creditsOffered: boolean, speechReady: boolean): Scene {
  const { progress, credits, unsaved, check, hotkeys, onGo, onChoose, onFinish } = props;
  const talk = keyFor(hotkeys?.snip, "Talk hotkey");
  const later = (stop: Stop): Scene["later"] => ({ label: "Set this up later", go: () => onGo(stop) });

  switch (progress.stop) {
    case "model":
      return {
        line: "This is how I think. Pick whichever suits you.",
        detail: "You can change it any time.",
        targets: ["ways"],
        later: later("speech"),
        extra: (
          <>
            <div data-guide="ways" data-guide-click="false" className="mt-3 grid gap-2">
              {WAYS.filter(({ way }) => way !== "credits" || creditsOffered).map(({ way, title, hint }) => (
                <button
                  key={way}
                  type="button"
                  onClick={() => onChoose(way)}
                  className="rounded-[10px] bg-background px-4 py-2.5 text-left outline-1 outline-border transition-colors hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring"
                >
                  <span className="block text-[14px] font-bold">{title}</span>
                  <span className="block text-[13px] text-muted-foreground">{hint}</span>
                </button>
              ))}
            </div>
            <p className="mt-3 text-[12.5px] leading-5 text-muted-foreground">
              Hamnava sends anonymous usage and error reports so we can fix problems. They never include your
              prompts, screen or files. Turn them off any time under Privacy.
            </p>
          </>
        ),
      };
    case "credits":
      if (credits)
        return {
          line: "That works. I can think now.",
          detail: "Your starter credits cover my voice, too.",
          next: { label: "Next", go: () => onGo("speech", "provider") },
        };
      return {
        line: "I'll wait here while you get the code.",
        detail: "Enter your email, sign in with the code, then turn on starter credits.",
        targets: ["credits-toggle", "credits-code", "credits-email"],
        later: { label: "Choose another way", go: () => onGo("model") },
      };
    case "key":
    case "local": {
      if (check.state === "works")
        return {
          line: "That works. I can think now.",
          next: { label: "Next", go: () => onGo("speech", "provider") },
        };
      if (check.state === "unchecked")
        return {
          line: "That's saved.",
          detail: "I can't check this one from here. Your first question will show whether it works.",
          next: { label: "Next", go: () => onGo("speech", "provider") },
        };
      if (check.state === "checking") return { line: "Checking that it works…" };
      const own = progress.stop === "key";
      const target = unsaved ? "save" : own ? "provider-key" : "provider-model";
      const failed = check.state === "failed" ? check : null;
      return {
        line: failed?.line ?? (own ? "Paste your key here." : "Choose a model Ollama has."),
        detail:
          failed?.fix ??
          (own
            ? "Pick a provider first if it isn't Anthropic. Save, and I'll check that it works."
            : "Fetch models, choose one that accepts images, then save. I'll check that it works."),
        targets: [target],
        later: { label: "Choose another way", go: () => onGo("model") },
      };
    }
    case "speech": {
      // The ready marker is listed first, so finding it means everything else is done.
      const targets = ["speech-ready", "speech-voice", "speech-consent", "speech-key"];
      if (speechReady)
        return {
          line: "Now I can talk. Want to hear?",
          detail: "Press Preview, or go on.",
          targets,
          next: { label: "Next", go: () => onGo("voice", "speech") },
        };
      return {
        line: "This is how I talk.",
        detail: "My voice comes from ElevenLabs. Add a key, turn on cloud speech and choose a voice.",
        targets,
        later: later("voice"),
      };
    }
    case "voice":
      return hearing(props);
    case "done":
      if (!progress.finished.includes("provider"))
        return {
          line: "I can't answer until I have a model.",
          detail: "Everything else can wait. It's all here in Settings.",
          next: { label: "Choose a model", go: () => onGo("model") },
          later: { label: "Finish for now", go: onFinish },
        };
      return {
        line: "That's everything. Want me to show you around?",
        detail: `It can wait. Hold ${talk} whenever you want to ask me something.`,
        next: { label: "Show me around", go: () => onGo("ask") },
        later: { label: "Not now", go: onFinish },
      };
    case "ask":
      return {
        line: "Ask me about anything you can see.",
        detail: `Hold ${talk}, circle something if it helps, and ask. Let go to send.${credits ? " Each question uses a little of your starter credits." : ""}`,
        targets: ["pet-talk"],
        next: { label: "Next", go: () => onGo("draw") },
      };
    case "draw":
      return {
        line: "I can draw things out, too.",
        detail: `Hold ${talk} and say "show me how a jet engine works". You can turn the model around.`,
        next: { label: "Next", go: () => onGo("do") },
      };
    case "do":
      return {
        line: "And I can do things for you.",
        detail: `Press ${keyFor(hotkeys?.chat, "chat hotkey")} and ask me to open an app. I ask before steps that matter, and ${keyFor(hotkeys?.abort, "Stop hotkey")} takes back control.`,
        targets: ["pet-stop"],
        next: { label: "Done", go: onFinish },
      };
  }
}

/** The voice input stop. It never holds anyone up: typing works without a voice model. */
function hearing({ voice, hotkeys, onGo, onDownload, onDecline }: Props): Scene {
  const next = { label: "Next", go: () => onGo("done", voice?.inUse ? "voice" : undefined) };
  const targets = ["voice-model"];
  const models = voice
    ? [voice.nano, voice.base, voice.small].filter((status) => status !== null)
    : [];
  if (voice?.askFirst) {
    const size = MODEL_SIZES[voice.config.model === "cohere_nano" && !voice.nano ? "base_en_q5" : voice.config.model];
    return {
      line: `I need a voice model to hear you (${size}).`,
      detail: "You're on a metered connection, so the download hasn't started.",
      targets: ["voice-ask"],
      next,
      extra: (
        <div data-guide="voice-ask" data-guide-click="false" className="mt-3 flex w-max gap-2">
          <Button type="button" variant="outline" size="sm" onClick={() => onDownload(voice.config.model)}>Download now</Button>
          <Button type="button" variant="ghost" size="sm" onClick={onDecline}>Not now</Button>
        </div>
      ),
    };
  }
  if (models.some((status) => status.downloading))
    return {
      line: "This is how I hear you.",
      detail: "The voice model is downloading. Carry on, and type to me until it's ready.",
      targets,
      next,
    };
  if (voice?.inUse)
    return { line: "I can hear you now.", detail: `Hold ${keyFor(hotkeys?.snip, "Talk hotkey")} and talk.`, targets, next };
  if (models.some((status) => status.error))
    return { line: "The voice model didn't download.", detail: "Retry it below, or go on and type to me instead.", targets, next };
  return { line: "I need a voice model to hear you.", detail: "Download it below, or go on and type to me instead.", targets, next };
}
