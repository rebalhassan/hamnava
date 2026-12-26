export type VoicePhase =
  | "idle"
  | "recording"
  | "transcribing"
  | "heard"
  | "error";
/** Transcripts at or above this whisper confidence send without review. */
export const AUTO_SEND_CONFIDENCE = 0.6;
export function shouldAutoSend(confidence: number): boolean {
  return Number.isFinite(confidence) && confidence >= AUTO_SEND_CONFIDENCE;
}
export interface DraftPolicy {
  text: string;
  phase: VoicePhase;
  busy: boolean;
  snipping: boolean;
  disclosure: boolean;
  composing: boolean;
  submitting: boolean;
}
export function canSubmitDraft(input: DraftPolicy): boolean {
  return (
    input.text.trim().length > 0 &&
    input.phase !== "recording" &&
    input.phase !== "transcribing" &&
    !input.busy &&
    !input.snipping &&
    !input.disclosure &&
    !input.composing &&
    !input.submitting
  );
}
export function canRecordVoice(
  input: Omit<DraftPolicy, "composing" | "submitting">,
): boolean {
  return (
    input.text.trim().length === 0 &&
    input.phase !== "recording" &&
    input.phase !== "transcribing" &&
    !input.busy &&
    !input.snipping &&
    !input.disclosure
  );
}
