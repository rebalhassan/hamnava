/** Runs one element's code with the canvas API as its named arguments; returns the error, if any. */
export function runChunk(code: string, api: Record<string, unknown>): string | null {
  try {
    // A block of its own, so the code may declare names the API also has (`const top`, `const state`).
    new Function(...Object.keys(api), `"use strict";\n{\n${code}\n}`)(...Object.values(api));
    return null;
  } catch (err) {
    return err instanceof Error ? err.message : String(err);
  }
}

/** A usable slider range from whatever the model sent: `[min, max, value]`. */
export function paramRange(min: number, max: number, value: number): [number, number, number] {
  if (!Number.isFinite(min) || !Number.isFinite(max) || min >= max) [min, max] = [0, 1];
  return [min, max, Number.isFinite(value) ? Math.min(max, Math.max(min, value)) : min];
}
