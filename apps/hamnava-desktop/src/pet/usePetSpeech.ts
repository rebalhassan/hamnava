import { useCallback, useEffect, useRef, useState } from "react";
import { onSpeechEvent, ttsStatus, ttsStop, speechError } from "../bridge/ttsCommands";
import type { SpeechEvent } from "../types/speech";
export type SpeechPhase = "idle" | "preparing" | "speaking";
export function usePetSpeech() {
  const [phase, setPhase] = useState<SpeechPhase>("idle"); const [error, setError] = useState<string | null>(null);
  const latest = useRef(0), terminal = useRef(0), currentPhase = useRef<SpeechPhase>("idle");
  const refreshRef = useRef<() => Promise<void>>(async () => { });
  const apply = useCallback((event: SpeechEvent) => {
    if (event.generation < latest.current || event.generation <= terminal.current) return;
    latest.current = event.generation;
    if (event.state === "preparing" || event.state === "speaking") { currentPhase.current = event.state; setPhase(event.state); setError(null); }
    else { terminal.current = event.generation; currentPhase.current = "idle"; setPhase("idle"); setError(event.state === "error" ? speechError(event) : null); }
  }, []);
  useEffect(() => {
    let disposed = false; let unlisten: (() => void) | undefined; let reading = false;
    const read = async () => {
      if (disposed || reading) return; reading = true; const fence = latest.current;
      try {
const status = await ttsStatus(); if (disposed) return;
        if (status?.active) apply(status.active);
        else if (fence === latest.current) { terminal.current = Math.max(terminal.current, fence); currentPhase.current = "idle"; setPhase("idle"); }
      } catch { /* Metadata failures never block text or invent an audio operation. */ }
      finally { reading = false; }
    };
    refreshRef.current = read;
    void (async () => { try { const remove = await onSpeechEvent(event => { if (!disposed) apply(event); }); if (disposed) { remove(); return; } unlisten = remove; } catch { } await read(); })();
    const timer = setInterval(() => { if (currentPhase.current !== "idle") void read(); }, 750);
    return () => { disposed = true; clearInterval(timer); unlisten?.(); refreshRef.current = async () => { }; };
  }, [apply]);
  const stop = useCallback(async () => {
    try { await ttsStop(); terminal.current = Math.max(terminal.current, latest.current); currentPhase.current = "idle"; setPhase("idle"); setError(null); }
    catch (failure) { setError(speechError(failure)); }
  }, []);
  const refresh = useCallback(async (admittedGeneration?: number) => {
    if (admittedGeneration !== undefined && admittedGeneration > terminal.current && admittedGeneration >= latest.current) {
      apply({ generation: admittedGeneration, owner: { kind: "preview" }, state: "preparing" });
    }
    await refreshRef.current();
  }, [apply]);
  const dismissError = useCallback((): void => setError(null), []);
  return { phase, error, stop, refresh, dismissError };
}
