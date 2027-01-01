import { TUNE_LENGTH } from "./hum";

const TUNE = "hamnava.tune";
const HELLO = "hamnava.hello";
const PLAYED = "hamnava.duet";

/** The five notes offered as buttons: C, D, E, G, A, which go together in any order. */
export const SCALE = [60, 62, 64, 67, 69];

/** What the pet sings over `note` in a tune that starts on `root`: a third above, kept in the major scale. */
export function harmony(note: number, root: number): number {
  const degree = (((note - root) % 12) + 12) % 12;
  return note + ([0, 5, 7].includes(degree) ? 4 : 3);
}

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Storage blocked: the tune lasts until Hamnava closes.
  }
}

export const saveTune = (notes: number[]): void => write(TUNE, JSON.stringify(notes));

/** The tune made in the Duet, or null if there is none. */
export function loadTune(): number[] | null {
  try {
    const notes: unknown = JSON.parse(read(TUNE) ?? "null");
    const fine =
      Array.isArray(notes) &&
      notes.length > 0 &&
      notes.length <= TUNE_LENGTH &&
      notes.every((note) => Number.isInteger(note) && note >= 24 && note <= 108);
    return fine ? (notes as number[]) : null;
  } catch {
    return null;
  }
}

/** Whether the tune plays when Hamnava starts. */
export const helloOn = (): boolean => read(HELLO) !== "0";
export const setHelloOn = (on: boolean): void => write(HELLO, on ? "1" : "0");

/** Whether the Duet has been on screen; after that, only setup resumes. */
export const duetPlayed = (): boolean => read(PLAYED) === "1";
export const markDuetPlayed = (): void => write(PLAYED, "1");
