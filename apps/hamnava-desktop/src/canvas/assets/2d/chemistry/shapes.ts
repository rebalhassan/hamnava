// Small drawing helpers shared by the chemistry assets.
import { type Pt, COLORS } from "../../../kit";

/** The convex hull of `pts` (monotone chain), counter-clockwise. */
export function convexHull(pts: Pt[]): Pt[] {
  const p = [...pts].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (p.length < 3) return p;
  const cross = (o: Pt, a: Pt, b: Pt): number => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lower: Pt[] = [];
  for (const q of p) {
    while (lower.length >= 2 && cross(lower[lower.length - 2], lower[lower.length - 1], q) <= 0) lower.pop();
    lower.push(q);
  }
  const upper: Pt[] = [];
  for (const q of [...p].reverse()) {
    while (upper.length >= 2 && cross(upper[upper.length - 2], upper[upper.length - 1], q) <= 0) upper.pop();
    upper.push(q);
  }
  return [...lower.slice(0, -1), ...upper.slice(0, -1)];
}

/** Points round a circle, for hulls. */
export const ringPts = (x: number, y: number, r: number, n = 12): Pt[] =>
  Array.from({ length: n }, (_, i): Pt => [x + r * Math.cos((i / n) * Math.PI * 2), y + r * Math.sin((i / n) * Math.PI * 2)]);

/** Element colours, CPK-like within the house palette (hydrogen grey, as white does not show on paper). */
export function elementColor(el: string): string {
  const map: Record<string, string> = {
    H: COLORS.grey, C: COLORS.ink, O: COLORS.red, N: COLORS.blue, F: COLORS.green, Cl: COLORS.green, Br: COLORS.copper,
    I: COLORS.purple, S: COLORS.gold, P: COLORS.copper, OH: COLORS.red, CH2OH: COLORS.ink,
  };
  return map[el] ?? COLORS.purple;
}

/** "lemon juice" as "lemonJuice", for anchor names. */
export function camelName(s: string): string {
  const words = s.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim().split(" ").filter(Boolean);
  return words.map((w, i) => (i === 0 ? w : w[0].toUpperCase() + w.slice(1))).join("") || "marker";
}
