import type { JSX } from "react";
import type { SpeechPhase } from "./usePetSpeech";
export function SpeechIndicator({ phase, onStop }: { phase: SpeechPhase; onStop: () => void }): JSX.Element | null {
  if (phase === "idle") return null;
  return <div className="speech-indicator" onClick={event => event.stopPropagation()}>
    <span role="status" aria-live="polite">{phase === "preparing" ? "Preparing speech" : "Speaking"}</span>
    <button type="button" aria-label="Stop speech" onClick={event => { event.stopPropagation(); onStop(); }}
      onKeyDown={event => { event.stopPropagation(); if (event.key === "Enter" || event.key === " ") { event.preventDefault(); onStop(); } }}
      onKeyUp={event => event.stopPropagation()}>Stop</button>
  </div>;
}
