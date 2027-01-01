/** Where the pet is while it walks someone through setup. */
export type Stop =
  | "model" | "credits" | "key" | "local" // choosing a model, then one of three ways to get it
  | "speech" | "voice" | "done"
  | "ask" | "draw" | "do"; // the tour, only for those who want it

/** A Settings page the guide ticks off. */
export type Finished = "provider" | "speech" | "voice";
export interface Progress { stop: Stop; finished: Finished[] }

/** The Settings page each stop happens on; `done` fits any. */
export const PAGE: Record<Stop, string | null> = {
  model: "provider", credits: "provider", key: "provider", local: "provider",
  speech: "speech", voice: "voice", done: null,
  ask: "pet", draw: "pet", do: "pet",
};

const WELCOMED = "hamnava.welcomed";
const GUIDE = "hamnava.guide";
export const START: Progress = { stop: "model", finished: [] };

/** Whether setup was finished or skipped. Unreadable storage counts as
 * finished, so a blocked store never replays the welcome on every launch. */
export function welcomed(): boolean {
  try {
    return localStorage.getItem(WELCOMED) === "1";
  } catch {
    return true;
  }
}

export function markWelcomed(): void {
  try {
    localStorage.setItem(WELCOMED, "1");
    localStorage.removeItem(GUIDE);
  } catch {
    // Storage blocked: nothing was remembered either.
  }
}

export function saveProgress(progress: Progress): void {
  try {
    localStorage.setItem(GUIDE, JSON.stringify(progress));
  } catch {
    // Storage blocked: setup starts over next time.
  }
}

/** Where setup was left, or its beginning. */
export function loadProgress(): Progress {
  try {
    const saved = JSON.parse(localStorage.getItem(GUIDE) ?? "null") as Partial<Progress> | null;
    if (!saved?.stop || !Object.keys(PAGE).includes(saved.stop) || !Array.isArray(saved.finished)) return START;
    return { stop: saved.stop, finished: saved.finished };
  } catch {
    return START;
  }
}
