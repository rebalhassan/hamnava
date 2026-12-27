import type { JSX } from "react";
import { Button } from "@/components/ui/button";
import type { ModelStatus } from "../bridge/coreCommands";
import type { ModelId } from "../types/core";

export const MODEL_NAMES: Record<ModelId, string> = {
  cohere_nano: "Transcribe 2 Nano",
  base_en_q5: "Whisper base",
  small_en_q5: "Whisper small",
};
export const MODEL_SIZES: Record<ModelId, string> = {
  cohere_nano: "386 MB",
  base_en_q5: "60 MB",
  small_en_q5: "190 MB",
};

interface Props {
  size: string;
  status: ModelStatus;
  disabled?: boolean;
  onStart: () => void;
  onCancel: () => void;
}

/** One speech model's download: start, progress with Cancel, or the error with Retry. */
export function ModelDownload({ size, status, disabled = false, onStart, onCancel }: Props): JSX.Element {
  if (status.downloading)
    return (
      <div className="flex items-center gap-3">
        <progress
          aria-label="Model download"
          max={1}
          value={status.progress}
          className="h-1.5 flex-1 accent-foreground"
        />
        <span className="w-9 text-right text-xs tabular-nums text-muted-foreground">
          {Math.floor(status.progress * 100)}%
        </span>
        <Button type="button" variant="outline" size="sm" disabled={disabled} onClick={onCancel}>
          Cancel download
        </Button>
      </div>
    );
  return (
    <div className="space-y-2">
      {status.error && (
        <p role="alert" className="text-xs text-destructive">
          {status.error}
        </p>
      )}
      <Button type="button" variant="outline" size="sm" disabled={disabled} onClick={onStart}>
        {status.error ? "Retry download" : `Download (${size})`}
      </Button>
    </div>
  );
}
