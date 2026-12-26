import { useCallback, useEffect, useRef, useState } from "react";
import { onCoreEvent } from "../bridge/coreEvents";
import {
  abortSession,
  acknowledgeDisclosure,
  circledClear,
  disclosureStatus,
  petConfig,
  petSnipClear,
  renderMarkdown,
  submitPrompt,
  userComposing,
} from "../bridge/coreCommands";
import type { CoreEvent, ProviderId, WorkerLabel } from "../types/core";
import { ttsNewPromptAttempt } from "../bridge/ttsCommands";

export interface Reply {
  text: string;
  html: string | null;
}
export interface PendingDisclosure {
  text: string;
  provider: ProviderId;
  endpoint?: string;
}
export type SendOutcome = "submitted" | "disclosure" | "rejected";
export interface PetChat {
  reply: Reply | null;
  busy: boolean;
  canStop: boolean;
  stop: () => Promise<void>;
  error: string | null;
  pendingDisclosure: PendingDisclosure | null;
  snip: string | null;
  attachSnip: (thumb: string) => void;
  removeSnip: () => void;
  /** Workers the user circled on their tabs, riding with the next prompt. */
  circled: WorkerLabel[];
  attachCircled: (workers: WorkerLabel[]) => void;
  removeCircled: () => void;
  notify: (message: string) => void;
  /** The user read the error. */
  dismissError: () => void;
  send: (text: string) => Promise<SendOutcome>;
  confirmDisclosure: () => Promise<void>;
  cancelDisclosure: () => void;
  clear: () => void;
}

export function usePetChat(): PetChat {
  const [reply, setReply] = useState<Reply | null>(null);
  const [busy, setBusy] = useState(false);
  const [canStop, setCanStop] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pendingDisclosure, setPendingDisclosure] =
    useState<PendingDisclosure | null>(null);
  const [snip, setSnip] = useState<string | null>(null);
  const [circled, setCircled] = useState<WorkerLabel[]>([]);
  const circledRef = useRef<WorkerLabel[]>([]);
  const agentStartedRef = useRef(false);
  const turnStartedRef = useRef(false);
  const stoppingRef = useRef(false);
  const stopEventsRef = useRef<CoreEvent[]>([]);
  const eventHandlerRef = useRef<(event: CoreEvent) => void>(() => {});
  const snipRef = useRef<string | null>(null);
  const pendingRef = useRef<PendingDisclosure | null>(null);
  const textRef = useRef("");
  const generationRef = useRef(0);
  const activeRef = useRef(false);
  const preparingRef = useRef(false);

  const pending = useCallback((value: PendingDisclosure | null): void => {
    pendingRef.current = value;
    setPendingDisclosure(value);
  }, []);

  // While a prompt waits on the user's review, workers' reports wait too.
  const reviewing = pendingDisclosure !== null;
  useEffect(() => {
    if (!reviewing) return;
    const tell = (composing: boolean): void => {
      void Promise.resolve()
        .then(() => userComposing(composing))
        .catch(() => {});
    };
    tell(true);
    return () => tell(false);
  }, [reviewing]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    const handleEvent = (event: CoreEvent): void => {
      if (stoppingRef.current) {
        if ("StateChanged" in event && event.StateChanged.to === "idle") {
          stoppingRef.current = false;
          stopEventsRef.current = [];
          setBusy(false);
          setError(null);
        } else if (stopEventsRef.current.length < 256) {
          // Bounded retry buffer: discarded on successful abort, replayed on IPC failure.
          stopEventsRef.current.push(event);
        }
        return;
      }
      if (!activeRef.current) return;
      if ("AgentSaid" in event) {
        // Shown while it works; the final answer replaces it.
        if (!textRef.current) setReply({ text: event.AgentSaid.text, html: null });
      } else if ("TextDelta" in event) {
        turnStartedRef.current = true;
        textRef.current += event.TextDelta.text;
        setReply({ text: textRef.current, html: null });
      } else if ("ResponseComplete" in event) {
        activeRef.current = false;
        setCanStop(false);
        setBusy(false);
        const generation = generationRef.current;
        const text = textRef.current;
        if (!text.trim()) {
          setReply(null);
          setError("Hamnava finished without a response. Please try again.");
          return;
        }
        void renderMarkdown(text)
          .then((html) => {
            if (generationRef.current === generation) setReply({ text, html });
          })
          .catch(() => undefined);
      } else if ("Failed" in event) {
        activeRef.current = false;
        setCanStop(false);
        setBusy(false);
        setError(event.Failed.user_message);
        if (!textRef.current.trim()) setReply(null);
      } else if ("StateChanged" in event && event.StateChanged.to !== "idle") {
        turnStartedRef.current = true;
        if (typeof event.StateChanged.to === "object") agentStartedRef.current = true;
      } else if ("StateChanged" in event && event.StateChanged.to === "idle" && turnStartedRef.current) {
        activeRef.current = false;
        setCanStop(false);
        setBusy(false);
        if (!textRef.current.trim()) setReply(null);
        setError(agentStartedRef.current
          ? "The agent run ended without a response. Please try again."
          : null);
      }
    };
    eventHandlerRef.current = handleEvent;
    void onCoreEvent(handleEvent).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      generationRef.current += 1;
      stopEventsRef.current = [];
      eventHandlerRef.current = () => {};
      unlisten?.();
    };
  }, []);

  const dispatch = useCallback(
    async (
      text: string,
      provider: ProviderId,
      generation: number,
      endpoint?: string,
    ): Promise<SendOutcome> => {
      if (generationRef.current !== generation) return "rejected";
      textRef.current = "";
      activeRef.current = true;
      agentStartedRef.current = false;
      turnStartedRef.current = false;
      setReply({ text: "", html: null });
      setError(null);
      setBusy(true);
      const attachment = snipRef.current;
      const circling = circledRef.current;
      try {
        if (circling.length > 0) {
          const destination = provider === "custom_api" ? endpoint : undefined;
          await submitPrompt(text, false, true, attachment !== null, provider, destination, true);
        } else if (provider === "custom_api") {
          await submitPrompt(text, false, true, attachment !== null, provider, endpoint);
        } else {
          await submitPrompt(text, false, true, attachment !== null, provider);
        }
        if (generationRef.current !== generation) return "rejected";
        setCanStop(activeRef.current);
        if (circledRef.current === circling && circling.length > 0) {
          circledRef.current = [];
          setCircled([]);
        }
        if (snipRef.current === attachment) {
          snipRef.current = null;
          setSnip(null);
        }
        return "submitted";
      } catch {
        if (generationRef.current === generation) {
          activeRef.current = false;
          setCanStop(false);
          setBusy(false);
          setError("Couldn't send your message. Your draft is still here.");
          if (!textRef.current.trim()) setReply(null);
        }
        return "rejected";
      }
    },
    [],
  );

  const send = useCallback(
    async (text: string): Promise<SendOutcome> => {
      const stopping = ttsNewPromptAttempt().catch(() => {});
      const trimmed = text.trim();
      if (
        !trimmed ||
        preparingRef.current ||
        activeRef.current ||
        stoppingRef.current ||
        pendingRef.current !== null
      )
        return "rejected";
      preparingRef.current = true;
      setBusy(true);
      const generation = ++generationRef.current;
      try {
        await stopping;
        const snapshot = await petConfig();
        const active = snapshot.active;
        const endpoint = active === "custom_api" ? snapshot.custom_api_endpoint ?? undefined : undefined;
        if (generationRef.current !== generation) return "rejected";
        const disclosed = active === "ollama" || (active === "custom_api" ? await disclosureStatus(active, endpoint) : await disclosureStatus(active));
        if (!disclosed) {
          if (generationRef.current !== generation) return "rejected";
          pending({ text: trimmed, provider: active, ...(endpoint === undefined ? {} : { endpoint }) });
          return "disclosure";
        }
        return await dispatch(trimmed, active, generation, endpoint);
      } catch {
        if (generationRef.current === generation)
          setError("Hamnava couldn't read its configuration.");
        return "rejected";
      } finally {
        if (generationRef.current === generation) {
          preparingRef.current = false;
          if (!activeRef.current) setBusy(false);
        }
      }
    },
    [dispatch, pending],
  );

  const confirmDisclosure = useCallback(async (): Promise<void> => {
    const value = pendingRef.current;
    if (!value || preparingRef.current || activeRef.current) return;
    preparingRef.current = true;
    setBusy(true);
    const generation = ++generationRef.current;
    try {
      const snapshot = await petConfig();
      const active = snapshot.active;
      const endpoint = active === "custom_api" ? snapshot.custom_api_endpoint ?? undefined : undefined;
      if (generationRef.current !== generation) return;
      if ((active !== value.provider && active !== "ollama") || (active === "custom_api" && endpoint !== value.endpoint)) {
        pending({ text: value.text, provider: active, ...(endpoint === undefined ? {} : { endpoint }) });
        return;
      }
      if (active === "custom_api") await acknowledgeDisclosure(active, endpoint);
      else if (active !== "ollama") await acknowledgeDisclosure(active);
      const latestSnapshot = await petConfig();
      const latest = latestSnapshot.active;
      const latestEndpoint = latest === "custom_api" ? latestSnapshot.custom_api_endpoint ?? undefined : undefined;
      if (generationRef.current !== generation) return;
      if (latest !== active || latestEndpoint !== endpoint) {
        pending({ text: value.text, provider: latest, ...(latestEndpoint === undefined ? {} : { endpoint: latestEndpoint }) });
        return;
      }
      if ((await dispatch(value.text, latest, generation, latestEndpoint)) === "submitted")
        pending(null);
    } catch {
      if (generationRef.current === generation)
        setError("Couldn't confirm your provider consent. Please retry.");
    } finally {
      if (generationRef.current === generation) {
        preparingRef.current = false;
        if (!activeRef.current) setBusy(false);
      }
    }
  }, [dispatch, pending]);

  const stop = useCallback(async (): Promise<void> => {
    if (!activeRef.current || stoppingRef.current) return;
    const generation = ++generationRef.current;
    stoppingRef.current = true;
    stopEventsRef.current = [];
    activeRef.current = false;
    preparingRef.current = false;
    setCanStop(false);
    if (!textRef.current.trim()) setReply(null);
    try {
      await abortSession();
      // Keep Send disabled until the actor acknowledges Idle, not merely enqueue.
    } catch {
      if (generationRef.current !== generation || !stoppingRef.current) return;
      stoppingRef.current = false;
      activeRef.current = true;
      setCanStop(true);
      setError("Couldn't stop the response. Please try again.");
      const deferred = stopEventsRef.current;
      stopEventsRef.current = [];
      deferred.forEach((event) => eventHandlerRef.current(event));
    }
  }, []);

  const cancelDisclosure = useCallback((): void => {
    if (activeRef.current) void abortSession();
    generationRef.current += 1;
    preparingRef.current = false;
    activeRef.current = false;
    stoppingRef.current = false;
    setCanStop(false);
    setBusy(false);
    pending(null);
  }, [pending]);
  const attachSnip = useCallback((thumb: string): void => {
    snipRef.current = thumb;
    setSnip(thumb);
  }, []);
  const removeSnip = useCallback((): void => {
    void petSnipClear().catch(() => undefined);
    snipRef.current = null;
    setSnip(null);
  }, []);
  const attachCircled = useCallback((workers: WorkerLabel[]): void => {
    circledRef.current = workers;
    setCircled(workers);
  }, []);
  const removeCircled = useCallback((): void => {
    if (circledRef.current.length > 0) void circledClear().catch(() => undefined);
    circledRef.current = [];
    setCircled([]);
  }, []);
  const notify = useCallback((message: string): void => setError(message), []);
  const dismissError = useCallback((): void => setError(null), []);
  const clear = useCallback((): void => {
    if (activeRef.current) void abortSession();
    generationRef.current += 1;
    preparingRef.current = false;
    textRef.current = "";
    activeRef.current = false;
    stoppingRef.current = false;
    setCanStop(false);
    setReply(null);
    setError(null);
    setBusy(false);
    pending(null);
    removeSnip();
    removeCircled();
  }, [pending, removeSnip, removeCircled]);

  return {
    reply,
    busy,
    canStop,
    stop,
    error,
    pendingDisclosure,
    snip,
    attachSnip,
    removeSnip,
    circled,
    attachCircled,
    removeCircled,
    notify,
    dismissError,
    send,
    confirmDisclosure,
    cancelDisclosure,
    clear,
  };
}
