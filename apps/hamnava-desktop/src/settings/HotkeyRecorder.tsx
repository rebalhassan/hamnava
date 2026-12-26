import { useRef, useState, type JSX, type KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { recordKey, recordModifierRelease } from "./recordKey";

interface Props {
  value: string;
  onChange: (accelerator: string) => void;
}

/** Click, then press the combination, like rebinding a key in a game. */
export function HotkeyRecorder({ value, onChange }: Props): JSX.Element {
  const [recording, setRecording] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);
  const [hint, setHint] = useState<string | null>(null);
  // Space/Enter finish a recording on keydown; swallow their keyup so the
  // button doesn't "click" itself straight back into recording.
  const swallowKeyUp = useRef(false);

  const stop = (): void => {
    setRecording(false);
    setPreview(null);
  };

  const onKeyDown = (evt: KeyboardEvent<HTMLButtonElement>): void => {
    if (!recording) return;
    evt.preventDefault();
    evt.stopPropagation();
    const result = recordKey(evt);
    switch (result.kind) {
      case "pending":
        setPreview(result.preview);
        break;
      case "cancel":
        swallowKeyUp.current = true;
        setHint(null);
        stop();
        break;
      case "invalid":
        setPreview(result.preview || null);
        setHint(result.reason);
        break;
      case "done":
        swallowKeyUp.current = true;
        setHint(null);
        stop();
        onChange(result.accelerator);
        break;
    }
  };

  const onKeyUp = (evt: KeyboardEvent<HTMLButtonElement>): void => {
    if (recording && navigator.platform.startsWith("Win")) {
      const result = recordModifierRelease(evt);
      if (result?.kind === "done") {
        evt.preventDefault();
        setHint(null);
        stop();
        onChange(result.accelerator);
        return;
      }
    }
    if (recording || swallowKeyUp.current) {
      evt.preventDefault();
      swallowKeyUp.current = false;
    }
  };

  return (
    <div className="space-y-1.5">
      <button
        type="button"
        className={cn(
          "inline-flex h-9 min-w-40 items-center rounded-[10px] border border-transparent bg-secondary px-3.5 font-mono text-[13px] transition-colors hover:bg-muted",
          recording && "border-ring bg-card text-muted-foreground",
        )}
        aria-live="polite"
        onClick={() => {
          setHint(null);
          setPreview(null);
          setRecording((r) => !r);
        }}
        onKeyDown={onKeyDown}
        onKeyUp={onKeyUp}
        onBlur={stop}
      >
        {recording ? (preview ?? "Press a key combination…") : value}
      </button>
      {hint && <p className="text-xs text-destructive">{hint}</p>}
    </div>
  );
}
