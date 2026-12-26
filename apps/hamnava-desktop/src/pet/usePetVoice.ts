import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  voiceCancel,
  voiceReject,
  voiceStart,
  voiceStatus,
  voiceStop,
  userComposing,
  type VoiceEvent,
  type VoiceStatus,
} from "../bridge/coreCommands";
import { canRecordVoice, type VoicePhase } from "./voiceDraft";

export interface VoiceOptions {
  busy: boolean;
  draft: string;
  snipping: boolean;
  disclosure: boolean;
  isSnipping?: () => boolean;
  isSubmitting?: () => boolean;
  /** A final transcript; the caller decides whether it sends itself. */
  onTranscript: (text: string, confidence: number) => void;
  /** No speech was heard; return true when the caller handled it. */
  onSilence?: () => boolean;
  onOpen: () => void;
  notify: (message: string) => void;
}
export interface PetVoice {
  phase: VoicePhase;
  sessionId: number | null;
  level: number;
  elapsedMs: number;
  confidence: number | null;
  hint: string | null;
  ready: VoiceStatus | null;
  pending: boolean;
  start: () => Promise<void>;
  stop: () => Promise<void>;
  cancel: () => Promise<void>;
  reset: () => void;
}

/** Best effort: a lost signal only delays or hurries a report turn. */
async function tellComposing(composing: boolean): Promise<void> {
  try {
    await userComposing(composing);
  } catch {
    // The core restarts with composing off; nothing to recover here.
  }
}

export function usePetVoice(options: VoiceOptions): PetVoice {
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const [phase, setPhase] = useState<VoicePhase>("idle");
  const [sessionId, setSessionId] = useState<number | null>(null);
  const [level, setLevel] = useState(0);
  const [elapsedMs, setElapsedMs] = useState(0);
  const [confidence, setConfidence] = useState<number | null>(null);
  const [hint, setHint] = useState<string | null>(null);
  const [ready, setReady] = useState<VoiceStatus | null>(null);
  const [captureLive, setCaptureLive] = useState(false);
  const phaseRef = useRef<VoicePhase>("idle");
  const owned = useRef<number | null>(null);
  const blocked = useRef(0);
  const starting = useRef(false);
  const generation = useRef(0);
  const live = useRef(true);
  const early = useRef(new Map<number, VoiceEvent>());
  const stage = useCallback((value: VoicePhase) => {
    phaseRef.current = value;
    setPhase(value);
  }, []);

  // From capture until the draft is sent or dropped, workers' reports wait.
  const composing =
    phase === "recording" || phase === "transcribing" || phase === "heard";
  useEffect(() => {
    if (!composing) return;
    void tellComposing(true);
    return () => void tellComposing(false);
  }, [composing]);

  const reset = useCallback((): void => {
    generation.current += 1;
    if (owned.current !== null)
      blocked.current = Math.max(blocked.current, owned.current);
    owned.current = null;
    starting.current = false;
    early.current.clear();
    stage("idle");
    setCaptureLive(false);
    setSessionId(null);
    setLevel(0);
    setElapsedMs(0);
    setConfidence(null);
    setHint(null);
  }, [stage]);
  const cancel = useCallback(async (): Promise<void> => {
    reset();
    try {
      await voiceCancel();
    } catch {
      if (live.current)
        optionsRef.current.notify("Couldn't stop voice input. Try again.");
    }
  }, [reset]);

  const receive = useCallback(
    (event: VoiceEvent): void => {
      if (!live.current || event.sessionId <= blocked.current) return;
      if (owned.current === null && starting.current) {
        // Fallback controls do not know the native ID until acknowledgment.
        // Buffer only the newest event per ID; never apply text speculatively.
        if (early.current.size >= 4 && !early.current.has(event.sessionId))
          return;
        early.current.set(event.sessionId, event);
        return;
      }
      if (owned.current !== event.sessionId) return;
      setSessionId(event.sessionId);
      if (event.kind === "recording") {
        starting.current = false;
        setCaptureLive(true);
        stage("recording");
        setElapsedMs(Math.min(60_000, Math.max(0, event.elapsedMs)));
        setLevel(
          Number.isFinite(event.level)
            ? Math.min(1, Math.max(0, event.level))
            : 0,
        );
      } else if (event.kind === "transcribing") {
        stage("transcribing");
        setCaptureLive(false);
        setLevel(0);
      } else {
        blocked.current = Math.max(blocked.current, event.sessionId);
        owned.current = null;
        starting.current = false;
        early.current.clear();
        setCaptureLive(false);
        setLevel(0);
        if (event.kind === "transcript" && event.text.trim()) {
          stage("heard");
          setConfidence(event.confidence);
          optionsRef.current.onTranscript(event.text.trim(), event.confidence);
        } else if (event.kind === "error") {
          stage("error");
          optionsRef.current.notify(event.message);
        } else {
          stage("idle");
          setSessionId(null);
          if (
            (event.kind === "silence" || event.kind === "transcript") &&
            !optionsRef.current.onSilence?.()
          )
            optionsRef.current.notify(
              "I didn't catch any speech. Try holding the talk hotkey again.",
            );
        }
      }
    },
    [stage],
  );

  const begin = useCallback(
    async (requestId: number | null): Promise<void> => {
      const current = optionsRef.current;
      if (
        !canRecordVoice({
          text: current.draft,
          phase: phaseRef.current,
          busy: current.busy || (current.isSubmitting?.() ?? false),
          snipping: current.isSnipping?.() ?? current.snipping,
          disclosure: current.disclosure,
        }) ||
        starting.current
      ) {
        setHint(
          current.disclosure
            ? "Review or cancel the cloud confirmation before recording."
            : (current.isSnipping?.() ?? current.snipping)
              ? "Finish or cancel the snip before recording."
              : current.busy || current.isSubmitting?.()
                ? "Wait for the current reply before recording."
                : current.draft.trim()
                  ? "Send or clear your draft before recording."
                  : "Voice input is already active. Stop or cancel it first.",
        );
        if (requestId !== null) {
          try {
            await voiceReject(requestId);
          } catch {
            /* Expiry remains the missing-panel fallback. */
          }
        }
        return;
      }
      if (requestId !== null && requestId <= blocked.current) {
        try {
          await voiceReject(requestId);
        } catch {
          /* Already released. */
        }
        return;
      }
      setHint(null);
      const token = ++generation.current;
      starting.current = true;
      owned.current = requestId;
      early.current.clear();
      setSessionId(requestId);
      setElapsedMs(0);
      setLevel(0);
      setConfidence(null);
      setCaptureLive(false);
      stage("recording");
      current.onOpen();
      // Reveal the panel alongside capture, not before it: waiting on this
      // main-thread round-trip delayed the microphone on every press. The
      // backend rejects disabled voice and missing models itself.
      void voiceStatus(true)
        .then((status) => {
          if (live.current) setReady(status);
        })
        .catch(() => undefined);
      try {
        const id = await voiceStart(requestId);
        if (!live.current || generation.current !== token) return;
        // A very short session may already have delivered its terminal event.
        if (id <= blocked.current) return;
        owned.current = id;
        starting.current = false;
        setCaptureLive(true);
        setSessionId(id);
        const event = early.current.get(id);
        early.current.clear();
        if (event) receive(event);
      } catch (error) {
        if (requestId !== null) {
          try {
            await voiceReject(requestId);
          } catch {
            /* Expiry fallback. */
          }
        }
        if (!live.current || generation.current !== token) return;
        if (owned.current !== null)
          blocked.current = Math.max(blocked.current, owned.current);
        owned.current = null;
        starting.current = false;
        early.current.clear();
        setSessionId(null);
        setLevel(0);
        const detail =
          error !== null && typeof error === "object"
            ? (error as { code?: string; message?: string })
            : {};
        if (detail.code === "expired") stage("idle");
        else {
          stage("error");
          current.notify(
            detail.message ??
              "Microphone couldn't start. Check Voice settings.",
          );
        }
      }
    },
    [receive, stage],
  );

  const start = useCallback(() => begin(null), [begin]);
  const stop = useCallback(async (): Promise<void> => {
    if (starting.current) {
      await cancel();
      return;
    }
    const id = owned.current;
    if (id === null || phaseRef.current !== "recording") return;
    try {
      await voiceStop(id);
    } catch {
      if (live.current)
        optionsRef.current.notify(
          "Couldn't finish voice capture. Cancel and try again.",
        );
    }
  }, [cancel]);

  useEffect(() => {
    live.current = true;
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void): void => {
      if (disposed) fn();
      else unlisteners.push(fn);
    };
    void listen<VoiceEvent>("voice-event", ({ payload }) => receive(payload))
      .then(keep)
      .catch(() => undefined);
    void listen<{ requestId: number }>("voice-start-request", ({ payload }) => {
      void begin(payload.requestId);
    })
      .then(keep)
      .catch(() => undefined);
    void listen("voice-config-changed", () => {
      void voiceStatus()
        .then((status) => {
          if (!disposed) setReady(status);
        })
        .catch(() => undefined);
    })
      .then(keep)
      .catch(() => undefined);
    void voiceStatus()
      .then(async (status) => {
        if (disposed) return;
        setReady(status);
        if (
          status.activeSession !== null &&
          !starting.current &&
          owned.current === null
        ) {
          blocked.current = Math.max(blocked.current, status.activeSession);
          await voiceCancel();
        }
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      live.current = false;
      generation.current += 1;
      unlisteners.forEach((fn) => fn());
      early.current.clear();
      owned.current = null;
      starting.current = false;
      void voiceCancel().catch(() => undefined);
    };
  }, [begin, receive]);

  return {
    phase,
    sessionId,
    level,
    elapsedMs,
    confidence,
    hint,
    ready,
    pending: phase === "recording" && !captureLive,
    start,
    stop,
    cancel,
    reset,
  };
}
