import type { JSX } from "react";
import type { DictationStatus } from "./useDictation";

const MESSAGES: Partial<Record<DictationStatus, string>> = {
  copied: "Couldn't type into a text field. Your words are copied: press Ctrl+V to paste them.",
  copied_partial: "Only part of your text may have been typed. All of it is copied: press Ctrl+V to paste it.",
  error: "Dictation couldn't finish. Check your microphone and the model in Settings.",
};

/** Whether a dictation ended in a way the user needs to hear about. */
export function hasNotice(status: DictationStatus): boolean {
  return MESSAGES[status] !== undefined;
}

/** Explains the rare dictation that didn't land in a field. */
export function DictationNotice({ status }: { status: DictationStatus }): JSX.Element | null {
  const message = MESSAGES[status];
  return message ? <div className="dictation-notice" role="status">{message}</div> : null;
}
