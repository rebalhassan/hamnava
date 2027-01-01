/** A reading must hold this close, in semitones, to count as one note. */
const STEADY = 0.5;
/** Readings in a row that make a note: 200 ms, so sliding between notes adds none. */
const READINGS = 5;
/** A break this long lets the same note be sung twice. */
const BREATH_MS = 120;
/** Quiet this long after singing means the tune is over. */
const QUIET_MS = 1200;
/** Notes in a tune. */
export const TUNE_LENGTH = 3;

/** Hertz as a MIDI note number, fractions included. */
export const toMidi = (hz: number): number => 69 + 12 * Math.log2(hz / 440);

/** Turns a stream of pitch readings into notes. */
export class HumTracker {
  /** Notes heard so far, as fractional MIDI numbers. */
  readonly notes: number[] = [];
  private run: number[] = [];
  private held: number | null = null;
  private heardAt = 0;

  /** Takes one reading; `hz` is null when nothing was sung. */
  push(hz: number | null, atMs: number): void {
    if (hz === null) {
      if (atMs - this.heardAt > BREATH_MS) {
        this.held = null;
        this.run = [];
      }
      return;
    }
    this.heardAt = atMs;
    const midi = toMidi(hz);
    // A voice wobbles and drifts around a note it is still holding.
    if (this.held !== null && Math.abs(midi - this.held) < 1) {
      this.run = [];
      return;
    }
    if (this.run.length > 0 && Math.abs(midi - this.run[0]) > STEADY) this.run = [];
    this.run.push(midi);
    if (this.run.length < READINGS) return;
    this.held = this.run.reduce((sum, each) => sum + each, 0) / this.run.length;
    this.notes.push(this.held);
    this.run = [];
  }

  /** Whether the tune is over: long enough, or sung and then quiet. */
  done(atMs: number): boolean {
    return this.notes.length >= TUNE_LENGTH || (this.notes.length > 0 && atMs - this.heardAt > QUIET_MS);
  }
}

/** Notes as sung, moved by whole octaves to where the pet sings. */
export function toTune(notes: number[]): number[] {
  if (notes.length === 0) return [];
  const middle = notes.reduce((sum, each) => sum + each, 0) / notes.length;
  const shift = 12 * Math.round((66 - middle) / 12);
  return notes.slice(0, TUNE_LENGTH).map((note) => Math.round(note) + shift);
}
