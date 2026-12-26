import type { JSX } from "react";

/** Compact status with live microphone levels or a local-processing pulse. */
export function VoiceIndicator({
  level,
  elapsedMs,
  transcribing,
  pending = false,
}: {
  level: number;
  elapsedMs: number;
  transcribing: boolean;
  pending?: boolean;
}): JSX.Element {
  const strength = Number.isFinite(level) ? Math.min(1, Math.max(0, level)) : 0;
  const elapsed = Math.min(60_000, Math.max(0, elapsedMs));
  return (
    <div className="voice-indicator" role="status" aria-live="polite">
      <span>
        {transcribing
          ? "Transcribing…"
          : pending
            ? "Starting microphone…"
            : `Listening · ${Math.floor(elapsed / 1000)}s`}
        {!transcribing && elapsed >= 55_000
          ? ` · ${Math.ceil((60_000 - elapsed) / 1000)}s left`
          : ""}
      </span>
      <span className="voice-wave" data-pulsing={transcribing || pending} aria-hidden="true">
        {[0.4, 0.75, 1, 0.75, 0.4].map((weight, index) => (
          <span
            key={index}
            className="voice-wave-bar"
            style={{
              transform: `scaleY(${(4 + (transcribing || pending ? 0 : strength * weight * 14)) / 18})`,
              animationDelay: `${index * -0.12}s`,
            }}
          />
        ))}
      </span>
    </div>
  );
}
