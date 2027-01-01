import { harmony } from "./tune";

/** Time from one note of a tune to the next. */
export const BEAT_MS = 560;

let context: AudioContext | null = null;

/** The page's one audio output; null where there is none. */
function output(): AudioContext | null {
  if (typeof AudioContext === "undefined") return null;
  context ??= new AudioContext();
  // Blocked until a click on some systems; harmless when already running.
  if (context.state === "suspended") void context.resume().catch(() => undefined);
  return context;
}

/** Hums one MIDI note, soft at both ends. */
export function hum(note: number, { delayMs = 0, lengthMs = 620, gain = 0.12 } = {}): void {
  const audio = output();
  if (!audio) return;
  const start = audio.currentTime + delayMs / 1000;
  const end = start + lengthMs / 1000;
  const volume = audio.createGain();
  volume.gain.setValueAtTime(0, start);
  volume.gain.linearRampToValueAtTime(gain, start + 0.06);
  volume.gain.exponentialRampToValueAtTime(0.001, end);
  volume.connect(audio.destination);
  const voice = audio.createOscillator();
  voice.type = "triangle";
  voice.frequency.value = 440 * 2 ** ((note - 69) / 12);
  voice.connect(volume);
  voice.start(start);
  voice.stop(end);
}

/** Hums a tune, with the pet's harmony over it if asked. */
export function playTune(notes: number[], { harmonised = false, gain = 0.12 } = {}): void {
  notes.forEach((note, index) => {
    const delayMs = index * BEAT_MS;
    hum(note, { delayMs, lengthMs: 900, gain });
    if (harmonised) hum(harmony(note, notes[0]), { delayMs: delayMs + 60, lengthMs: 900, gain: gain * 0.7 });
  });
}
