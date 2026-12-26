import type { JSX } from "react";

/** The existing pet microphone glyph, shared by collapsed and inline controls. */
export function MicrophoneIcon(): JSX.Element {
  return (
    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
      <rect x="9" y="2" width="6" height="12" rx="3" fill="currentColor" />
      <path d="M5 10v2a7 7 0 0 0 14 0v-2M12 19v3M8 22h8" stroke="currentColor" strokeWidth="2" fill="none" />
    </svg>
  );
}
