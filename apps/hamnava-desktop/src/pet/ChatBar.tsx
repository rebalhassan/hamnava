import { useEffect, useId, useRef, useState, type FormEvent, type JSX, type KeyboardEvent } from "react";
import { MicrophoneIcon } from "./MicrophoneIcon";
import { canSubmitDraft, type VoicePhase } from "./voiceDraft";
import type { WorkerLabel } from "../types/core";

interface ChatBarProps {
  disabled: boolean;
  text: string;
  onTextChange: (text: string) => void;
  onSubmit: () => Promise<void>;
  canStop?: boolean;
  onStop?: () => Promise<void>;
  snip: string | null;
  onRemoveSnip: () => void;
  /** Workers circled on their tabs, riding with the next prompt. */
  circled?: WorkerLabel[];
  onRemoveCircled?: () => void;
  phase?: VoicePhase;
  snipping?: boolean;
  disclosure?: boolean;
  focusInput?: boolean;
  onSnip?: () => void;
  snipAvailable?: boolean;
  onActivate?: () => void;
  onRecord?: () => void;
  recordAvailable?: boolean;
  voiceHint?: string;
}

/** One controlled editor for both typed text and locally transcribed drafts. */
export function ChatBar({
  disabled,
  text,
  onTextChange,
  onSubmit,
  canStop = false,
  onStop,
  snip,
  onRemoveSnip,
  circled = [],
  onRemoveCircled,
  phase = "idle",
  snipping = false,
  disclosure = false,
  focusInput = true,
  onSnip,
  snipAvailable = false,
  onActivate,
  onRecord,
  recordAvailable = false,
  voiceHint,
}: ChatBarProps): JSX.Element {
  const hintId = useId();
  const inputRef = useRef<HTMLInputElement & HTMLTextAreaElement>(null);
  const [expanded, setExpanded] = useState(false);
  const composing = useRef(false);
  const submitting = useRef(false);
  useEffect(() => {
    if (
      focusInput &&
      !snipping &&
      phase !== "recording" &&
      phase !== "transcribing"
    )
      inputRef.current?.focus();
  }, [focusInput, snipping, phase, expanded]);
  const allowed = (): boolean =>
    canSubmitDraft({
      text,
      phase,
      busy: disabled,
      snipping,
      disclosure,
      composing: composing.current,
      submitting: submitting.current,
    });
  const submit = (evt: FormEvent): void => {
    evt.preventDefault();
    if (!allowed()) return;
    submitting.current = true;
    void onSubmit()
      .catch(() => undefined)
      .finally(() => {
        submitting.current = false;
      });
  };
  const editorProps = {
    ref: inputRef,
    "aria-label": phase === "heard" ? "Voice draft" : "Message",
    "aria-describedby": voiceHint ? hintId : undefined,
    title: voiceHint,
    onPointerDown: onActivate,
    value: text,
    onChange: (evt: { target: { value: string } }) => onTextChange(evt.target.value),
    onCompositionStart: () => {
      composing.current = true;
    },
    onCompositionEnd: () => {
      composing.current = false;
    },
    onKeyDown: (evt: KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      if (evt.key !== "Enter") return;
      if (evt.nativeEvent.isComposing || evt.nativeEvent.keyCode === 229 || composing.current)
        evt.preventDefault();
      // Expanded editor: Enter is a newline, Ctrl/Cmd+Enter sends.
      else if (expanded && (evt.ctrlKey || evt.metaKey)) {
        evt.preventDefault();
        evt.currentTarget.form?.requestSubmit();
      }
    },
    placeholder: "Tell Hamnava what to do…",
  };
  return (
    <form className={expanded ? "chat-bar chat-bar-expanded" : "chat-bar"} onSubmit={submit}>
      <div className="chat-bar-editor">
        {snip && (
          <span className="chat-bar-snip">
            <img src={snip} alt="Snip attached" />
            <button type="button" aria-label="Remove snip" onClick={onRemoveSnip}>
              ×
            </button>
          </span>
        )}

        {circled.length > 0 && (
          <span className="chat-bar-circled" title={circled.map((worker) => worker.name).join(", ")}>
            <span className="chat-bar-circled-names">
              → {circled.map((worker) => worker.name).join(", ")}
            </span>
            <button type="button" aria-label="Remove circled workers" onClick={onRemoveCircled}>
              ×
            </button>
          </span>
        )}
        {expanded ? <textarea rows={6} {...editorProps} /> : <input {...editorProps} />}
      </div>
      <div className="chat-bar-controls">
        <button
          type="button"
          className="chat-bar-action"
          aria-label={expanded ? "Collapse editor" : "Expand editor"}
          title={expanded ? "Collapse editor" : "Expand editor"}
          aria-pressed={expanded}
          onClick={() => setExpanded((on) => !on)}
        >
          {expanded ? "⤡" : "⤢"}
        </button>
        {onRecord && (
          <button
            type="button"
            className="chat-bar-action"
            aria-label="Record voice"
            title="Record voice"
            onClick={onRecord}
            disabled={!recordAvailable || disabled || snipping || disclosure}
          >
            <MicrophoneIcon />
          </button>
        )}
        {snipAvailable && (
          <button
            type="button"
            className="chat-bar-action"
            aria-label="Attach snip"
            onClick={onSnip}
            disabled={disabled || snipping || disclosure}
          >
            ✂
          </button>
        )}
        {canStop && onStop ? (
          <button
            type="button"
            className="chat-bar-send"
            aria-label="Stop response"
            title="Stop response"
            onClick={() => { void onStop().catch(() => undefined); }}
          >
            ■
          </button>
        ) : (
          <button
            type="submit"
            className="chat-bar-send"
            aria-label="Send"
            disabled={!allowed()}
          >
            ↑
          </button>
        )}
      </div>
      {voiceHint && (
        <span id={hintId} className="visually-hidden" role="status">
          {voiceHint}
        </span>
      )}
    </form>
  );
}
