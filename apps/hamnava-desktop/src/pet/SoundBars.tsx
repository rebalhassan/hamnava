import type { JSX } from "react";

const PROFILE = [0.45, 0.75, 1, 0.75, 0.45];

interface Props {
  level: number;
  /** Red for a question to the agent, green for dictation. */
  tone?: "ask" | "dictation";
  label?: string;
}

/** Tiny neon level meter under the sprite: the only sign the pet is listening. */
export function SoundBars({ level, tone = "ask", label = "Listening" }: Props): JSX.Element {
  const strength = Number.isFinite(level) ? Math.min(1, Math.max(0, level) * 2.5) : 0;
  return (
    <div className="sound-bars" data-tone={tone} role="status" aria-label={label}>
      {PROFILE.map((weight, i) => (
        <span key={i} style={{ transform: `scaleY(${0.2 + 0.8 * strength * weight})` }} />
      ))}
    </div>
  );
}
