import type { SessionState } from "../types/core";

/** Frame order in public/pet/states.png (five equal square cells). */
export const PET_POSES = ["idle", "listening", "thinking", "working", "speaking"] as const;
export type PetPose = (typeof PET_POSES)[number];

/** Resolve only observed actor/audio activity; never ask the model for a pose. */
export function petPose(state: SessionState, voicePhase: string, speechPhase: string): PetPose {
  if (voicePhase === "recording") return "listening";
  if (speechPhase === "speaking") return "speaking";
  if (voicePhase === "transcribing") return "thinking";
  if (typeof state === "object") {
    if (state.agent === "executing" || state.agent === "observing") return "working";
    if (state.agent === "planning") return "thinking";
    return "idle";
  }
  if (state === "listening") return "listening";
  if (["preparing", "inferring", "responding", "transcribing"].includes(state)) return "thinking";
  return "idle";
}
