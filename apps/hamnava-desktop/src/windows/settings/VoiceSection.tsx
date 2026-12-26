import type { JSX, Ref } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import type { VoiceStatus } from "../../bridge/coreCommands";
import type { AppConfig, ModelId } from "../../types/core";

interface Props {
  config: AppConfig;
  voice: VoiceStatus | null;
  downloading: boolean;
  setupPending: boolean;
  headingRef: Ref<HTMLHeadingElement>;
  onChange: (config: AppConfig) => void;
  onSetup: (cancel: boolean) => void;
}

/** Local speech-to-text: switch, recording mode and model download. */
export function VoiceSection({
  config,
  voice,
  downloading,
  setupPending,
  headingRef,
  onChange,
  onSetup,
}: Props): JSX.Element {
  const patch = (next: Partial<AppConfig["voice"]>): void =>
    onChange({ ...config, voice: { ...config.voice, ...next } });
  const selected =
    config.voice.model === "base_en_q5" ? voice?.base : voice?.small;
  return (
    <Section
      id="voice-heading"
      headingRef={headingRef}
      title="Voice"
      description="English-only local transcription. Audio stays on this device. Reviewed text and any attached snips go to your chosen reply provider only after you send and confirm its cloud disclosure."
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
        hint={
          <>
            Unquantized CPU memory reference:{" "}
            {config.voice.model === "base_en_q5" ? "base ≈388 MB" : "small ≈852 MB"}
            . Quantized weights are smaller, but inference scratch remains.
            Actual peaks need measurement.
          </>
        }
      >
        <NativeSelect
          id="voice-model"
          aria-label="Voice model"
          value={config.voice.model}
          disabled={downloading}
          onChange={(event) => patch({ model: event.target.value as ModelId })}
        >
          <option value="base_en_q5">base.en q5_1 — recommended, lighter</option>
          <option value="small_en_q5">
            small.en q5_1 — higher accuracy, heavier
          </option>
        </NativeSelect>
      </Field>
      <Field
        label="Local model"
        hint="Downloads happen only when you click Download. Cancelled downloads can resume. Uses your system's default microphone. Models load only for transcription and unload after 120 seconds idle; only one stays resident."
        className="border-b-0"
      >
        <p className="text-[13px]">
          {selected?.installed
            ? "Local model installed and verified."
            : "A verified Whisper model and Silero VAD are required before recording."}
        </p>
        {downloading ? (
          <div className="flex items-center gap-3">
            <progress
              aria-label="Model download"
              max={1}
              value={selected?.progress ?? 0}
              className="h-1.5 flex-1 accent-foreground"
            />
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={setupPending}
              onClick={() => onSetup(true)}
            >
              Cancel download
            </Button>
          </div>
        ) : (
          !selected?.installed && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={setupPending || voice === null}
              onClick={() => onSetup(false)}
            >
              {selected?.error ? "Retry download" : "Download model"}
            </Button>
          )
        )}
        {selected?.error && (
          <p className="text-xs text-destructive">{selected.error}</p>
        )}
      </Field>
    </Section>
  );
}
