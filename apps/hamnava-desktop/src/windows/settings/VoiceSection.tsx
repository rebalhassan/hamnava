import type { JSX, Ref } from "react";
import { Field, Section } from "@/components/field";
import { MODEL_NAMES, MODEL_SIZES, ModelDownload } from "@/components/ModelDownload";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import type { VoiceStatus } from "../../bridge/coreCommands";
import type { AppConfig, ModelId } from "../../types/core";
import { LanguageField } from "./LanguageField";

const MODELS: ModelId[] = ["cohere_nano", "base_en_q5", "small_en_q5"];

interface Props {
  config: AppConfig;
  voice: VoiceStatus | null;
  setupPending: boolean;
  headingRef: Ref<HTMLHeadingElement>;
  onChange: (config: AppConfig) => void;
  onDownload: (model: ModelId) => void;
  onCancel: () => void;
}

/** Local speech-to-text: switch, recording mode, model and language. */
export function VoiceSection({
  config,
  voice,
  setupPending,
  headingRef,
  onChange,
  onDownload,
  onCancel,
}: Props): JSX.Element {
  const patch = (next: Partial<AppConfig["voice"]>): void =>
    onChange({ ...config, voice: { ...config.voice, ...next } });
  const saved = config.voice.model;
  // Until the status arrives, trust the saved choice.
  const hasNano = voice ? voice.nano !== null : saved === "cohere_nano";
  const chosen: ModelId = saved === "cohere_nano" && !hasNano ? "base_en_q5" : saved;
  const statuses = voice && {
    cohere_nano: voice.nano,
    base_en_q5: voice.base,
    small_en_q5: voice.small,
  };
  const selected = statuses?.[chosen] ?? null;
  // A download goes on whatever the menu shows, so it must stay in sight.
  const other = MODELS.find((model) => model !== chosen && statuses?.[model]?.downloading);
  const otherStatus = other && statuses?.[other];
  return (
    <Section
      id="voice-heading"
      headingRef={headingRef}
      title="Voice"
      description="Speech is turned into text on this computer. The text, and any screenshot you attach, goes to your model provider when you send it."
    >
      <Field label="Voice input" htmlFor="voice-enabled">
        <div className="flex items-center gap-3">
          <Switch
            id="voice-enabled"
            checked={config.voice.enabled}
            onCheckedChange={(enabled) => patch({ enabled })}
          />
          <label htmlFor="voice-enabled" className="text-[13px]">
            Enable voice input
          </label>
        </div>
      </Field>
      <Field label="Recording mode" htmlFor="voice-mode">
        <NativeSelect
          id="voice-mode"
          value={config.voice.mode}
          onChange={(event) =>
            patch({ mode: event.target.value as AppConfig["voice"]["mode"] })
          }
        >
          <option value="hold" disabled={voice?.holdSupported === false}>
            Hold to record
          </option>
          <option value="toggle">Press to start / press to stop</option>
        </NativeSelect>
        {voice?.holdSupported === false && (
          <div className="space-y-2">
            <p className="text-xs leading-5 text-muted-foreground">
              Shortcut release detection is unavailable. Use toggle mode or the
              pet's Record / Stop controls.
            </p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => patch({ mode: "toggle" })}
            >
              Use toggle mode
            </Button>
          </div>
        )}
      </Field>
      <Field
        label="Voice model"
        htmlFor="voice-model"
        guide="voice-model"
        hint="Cancelled downloads can resume. Uses your system's default microphone. Models load only for transcription and unload after 120 seconds idle; only one stays resident."
        className={chosen === "cohere_nano" ? undefined : "border-b-0"}
      >
        <NativeSelect
          id="voice-model"
          aria-label="Voice model"
          value={chosen}
          onChange={(event) => patch({ model: event.target.value as ModelId })}
        >
          {hasNano && (
            <option value="cohere_nano">Transcribe 2 Nano (recommended, 14 languages, 386 MB)</option>
          )}
          <option value="base_en_q5">
            {hasNano ? "Whisper base (English only, 60 MB)" : "Whisper base (recommended, English only, 60 MB)"}
          </option>
          <option value="small_en_q5">Whisper small (English only, 190 MB)</option>
        </NativeSelect>
        {voice && (
          <p className="text-[13px]">
            {voice.inUse ? `In use now: ${MODEL_NAMES[voice.inUse]}` : "No voice model is installed yet."}
          </p>
        )}
        {other && otherStatus && (
          <div className="space-y-2">
            <p className="text-[13px]">
              Downloading {MODEL_NAMES[other]} ({MODEL_SIZES[other]}).
            </p>
            <ModelDownload
              size={MODEL_SIZES[other]}
              status={otherStatus}
              disabled={setupPending}
              onStart={() => onDownload(other)}
              onCancel={onCancel}
            />
          </div>
        )}
        {selected && (!selected.installed || selected.downloading) && (
          <ModelDownload
            size={MODEL_SIZES[chosen]}
            status={selected}
            disabled={setupPending}
            onStart={() => onDownload(chosen)}
            onCancel={onCancel}
          />
        )}
      </Field>
      {chosen === "cohere_nano" && (
        <LanguageField hint="Also used by Dictation. Applies right away." />
      )}
    </Section>
  );
}
