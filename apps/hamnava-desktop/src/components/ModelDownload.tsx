import type { JSX } from "react";
import { Button } from "@/components/ui/button";
import type { ModelStatus } from "../bridge/coreCommands";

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
