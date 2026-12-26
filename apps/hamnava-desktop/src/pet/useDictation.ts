import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";

export type DictationStatus =
  | "idle"
  | "preparing"
  | "listening"
  | "finishing"
  | "copied"
  | "copied_partial"
  | "error";

/** What the pet does, and says to screen readers, at each step of a dictation. */
export const DICTATION = {
  preparing: { label: "Preparing dictation", pose: "listening" },
  listening: { label: "Listening for dictation", pose: "listening" },
  finishing: { label: "Typing dictation", pose: "thinking" },
} as const;

interface Notice {
  generation: number;
  status: DictationStatus;
}

/** How long a finished dictation's message stays up. */
const NOTICE_MS = 5_000;

/** Follows Rust's dictation events: what it is doing and how loud the microphone is. */
export function useDictation(): { status: DictationStatus; level: number } {
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [level, setLevel] = useState(0);
  const generation = useRef(0);

  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void): void => {
      if (disposed) fn();
      else unlisteners.push(fn);
    };
    void listen<Notice>("dictation-status", ({ payload }) => {
      if (disposed || payload.generation < generation.current) return;
      generation.current = payload.generation;
      clearTimeout(timer);
      setStatus(payload.status);
      if (payload.status !== "listening") setLevel(0);
      if (["copied", "copied_partial", "error"].includes(payload.status))
        timer = setTimeout(() => setStatus("idle"), NOTICE_MS);
    }).then(keep).catch(() => undefined);
    void listen<number>("dictation-level", ({ payload }) => {
      if (!disposed) setLevel(payload);
    }).then(keep).catch(() => undefined);
    return () => {
      disposed = true;
      clearTimeout(timer);
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  return { status, level };
}

/** Whether the pet should show its dictation bars. */
export function isDictating(
  status: DictationStatus,
): status is keyof typeof DICTATION {
  return status in DICTATION;
}
