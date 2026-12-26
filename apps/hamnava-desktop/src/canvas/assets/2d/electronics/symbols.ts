// The standard circuit symbols, each drawn along a wire in its own frame: u runs from the terminal current enters
// (0) to the one it leaves (len), v is the distance off the wire (+ is the outward side of the loop). A symbol
// never knows where it is; the layout hands it P(u, v), which maps that frame onto the board.
import { type Pt, COLORS, PAPER, arrowLine, line, poly, tint } from "../../../kit";
import type { Part, Style } from "./netlist";

export type Map = (u: number, v: number) => Pt;
export interface DrawOpts { lit: boolean; k: number; style: Style }
export interface Shape {
  /** Length along the wire, terminal to terminal. */
  len: number;
  /** How far it reaches off the wire on the outward (+v) and inward (-v) sides. */
  out: number;
  inn: number;
  /** A letter drawn in the middle (A, V, M). */
  letter?: string;
  draw(c: CanvasRenderingContext2D, P: Map, o: DrawOpts): void;
}

const ring = (c: CanvasRenderingContext2D, at: Pt, r: number, fill: string, stroke: string, w: number): void => {
  c.beginPath();
  c.arc(at[0], at[1], r, 0, Math.PI * 2);
  c.fillStyle = fill;
  c.fill();
  c.lineWidth = w;
  c.strokeStyle = stroke;
  c.stroke();
};
const glow = (c: CanvasRenderingContext2D, at: Pt, r: number, color: string): void => {
  c.save();
  const g = c.createRadialGradient(at[0], at[1], r * 0.4, at[0], at[1], r);
  g.addColorStop(0, tint(color, 0.35));
  g.addColorStop(1, "rgba(244,239,227,0)");
  c.fillStyle = g;
  c.beginPath();
  c.arc(at[0], at[1], r, 0, Math.PI * 2);
  c.fill();
  c.restore();
};
/** A + or - sign, upright on the screen whatever the wire's direction. */
const sign = (c: CanvasRenderingContext2D, at: Pt, plus: boolean, r: number, w: number): void => {
  line(c, [[at[0] - r, at[1]], [at[0] + r, at[1]]], COLORS.ink, w);
  if (plus) line(c, [[at[0], at[1] - r], [at[0], at[1] + r]], COLORS.ink, w);
};

/** The symbol for `p` at scale `k` (1 is the reference size). */
export function shape(p: Part, k: number): Shape {
  const W = (o: DrawOpts): number => Math.max(2, 3 * o.k);
  switch (p.type) {
    case "cell":
    case "battery": {
      // Long thin plate +, short thick plate -; current leaves by the long plate.
      const n = p.type === "cell" ? 1 : p.cells;
      const gap = 16 * k;
      const join = 12 * k;
      const len = n * gap + (n - 1) * join;
      return {
        len, out: 26 * k, inn: 42 * k,
        draw: (c, P, o) => {
          // + by the long plate and - by the short one, on the inside of the loop.
          sign(c, P(len, -35 * k), true, 5 * k, W(o) * 0.75);
          sign(c, P(0, -35 * k), false, 5 * k, W(o) * 0.75);
          for (let i = 0; i < n; i++) {
            const u = i * (gap + join);
            c.lineCap = "butt";
            line(c, [P(u, -12 * k), P(u, 12 * k)], COLORS.ink, W(o) * 2.4);
            line(c, [P(u + gap, -26 * k), P(u + gap, 26 * k)], COLORS.ink, W(o));
            if (i < n - 1) line(c, [P(u + gap, 0), P(u + gap + join, 0)], COLORS.ink, W(o));
          }
        },
      };
    }
    case "dc":
    case "ac": {
      const R = 22 * k;
      return {
        len: 2 * R, out: R, inn: R,
        draw: (c, P, o) => {
          const at = P(R, 0);
          ring(c, at, R, PAPER, COLORS.ink, W(o));
          if (p.type === "dc") {
            sign(c, P(R + R * 0.48, 0), true, 5 * k, W(o) * 0.8);
            sign(c, P(R * 0.52, 0), false, 5 * k, W(o) * 0.8);
          } else {
            const pts: Pt[] = Array.from({ length: 25 }, (_, i) => [at[0] - R * 0.6 + (R * 1.2 * i) / 24, at[1] - R * 0.32 * Math.sin((i / 24) * Math.PI * 2)]);
            line(c, pts, COLORS.ink, W(o) * 0.9);
          }
        },
      };
    }
    case "resistor":
    case "variable-resistor": {
      const len = 60 * k;
      const h = 11 * k;
      const variable = p.type === "variable-resistor";
      return {
        len, out: variable ? 24 * k : h, inn: variable ? 24 * k : h,
        draw: (c, P, o) => {
          if (o.style === "us") {
            const pts: Pt[] = [P(0, 0)];
            for (let i = 0; i < 6; i++) pts.push(P(5 * k + i * 10 * k, i % 2 === 0 ? h : -h));
            pts.push(P(len, 0));
            line(c, pts, COLORS.ink, W(o));
          } else {
            poly(c, [P(0, -h), P(len, -h), P(len, h), P(0, h)], PAPER, COLORS.ink, W(o));
          }
          if (variable) arrowLine(c, [P(8 * k, -21 * k), P(len - 6 * k, 22 * k)], COLORS.ink, W(o) * 0.8, 10 * k);
        },
      };
    }
    case "lamp": {
      const R = 19 * k;
      return {
        len: 2 * R, out: R, inn: R,
        draw: (c, P, o) => {
          const at = P(R, 0);
          if (o.lit) glow(c, at, R * 1.45, COLORS.gold);
          ring(c, at, R, o.lit ? tint(COLORS.gold, 0.6) : PAPER, COLORS.ink, W(o));
          const d = R * 0.7;
          line(c, [[at[0] - d, at[1] - d], [at[0] + d, at[1] + d]], COLORS.ink, W(o));
          line(c, [[at[0] - d, at[1] + d], [at[0] + d, at[1] - d]], COLORS.ink, W(o));
        },
      };
    }
    case "led":
    case "diode": {
      // The triangle points the way conventional current passes: anode (base) to cathode (bar).
      const len = 32 * k;
      const h = 13 * k;
      const led = p.type === "led";
      const U = (u: number): number => (p.reverse ? len - u : u);
      return {
        len, out: led ? 31 * k : h + 1, inn: h + 1,
        draw: (c, P, o) => {
          line(c, [P(U(0), 0), P(U(4 * k), 0)], COLORS.ink, W(o));
          line(c, [P(U(26 * k), 0), P(U(len), 0)], COLORS.ink, W(o));
          if (led && o.lit) glow(c, P(len / 2, 0), 26 * k, COLORS.red);
          poly(c, [P(U(4 * k), -h), P(U(4 * k), h), P(U(26 * k), 0)], led && o.lit ? COLORS.red : COLORS.ink, led && o.lit ? COLORS.red : COLORS.ink, W(o) * 0.6);
          line(c, [P(U(26 * k), -h), P(U(26 * k), h)], COLORS.ink, W(o));
          if (led) {
            const col = o.lit ? COLORS.red : COLORS.ink;
            arrowLine(c, [P(U(10 * k), 16 * k), P(U(18 * k), 30 * k)], col, W(o) * 0.7, 8 * k);
            arrowLine(c, [P(U(18 * k), 14 * k), P(U(26 * k), 28 * k)], col, W(o) * 0.7, 8 * k);
          }
        },
      };
    }
    case "switch":
    case "button": {
      const len = 52 * k;
      const r = 3.5 * k;
      const [a, b] = [6 * k, len - 6 * k];
      const button = p.type === "button";
      return {
        len, out: button ? 26 * k : 24 * k, inn: r + 2,
        draw: (c, P, o) => {
          line(c, [P(0, 0), P(a - r, 0)], COLORS.ink, W(o));
          line(c, [P(b + r, 0), P(len, 0)], COLORS.ink, W(o));
          if (button) {
            const y = p.closed ? r + 1 : 12 * k;
            line(c, [P(a - 3 * k, y), P(b + 3 * k, y)], COLORS.ink, W(o));
            line(c, [P(len / 2, y), P(len / 2, y + 12 * k)], COLORS.ink, W(o));
            line(c, [P(len / 2 - 8 * k, y + 12 * k), P(len / 2 + 8 * k, y + 12 * k)], COLORS.ink, W(o));
          } else {
            const L = b - a;
            const end = p.closed ? P(b, 0) : P(a + L * Math.cos(Math.PI / 6), L * Math.sin(Math.PI / 6) * 0.92);
            line(c, [P(a, 0), end], COLORS.ink, W(o));
          }
          ring(c, P(a, 0), r, PAPER, COLORS.ink, W(o) * 0.8);
          ring(c, P(b, 0), r, PAPER, COLORS.ink, W(o) * 0.8);
        },
      };
    }
    case "capacitor": {
      const len = 14 * k;
      return {
        len, out: 23 * k, inn: 23 * k,
        draw: (c, P, o) => {
          c.lineCap = "butt";
          line(c, [P(0, -22 * k), P(0, 22 * k)], COLORS.ink, W(o) * 1.3);
          line(c, [P(len, -22 * k), P(len, 22 * k)], COLORS.ink, W(o) * 1.3);
        },
      };
    }
    case "fuse": {
      const len = 54 * k;
      const h = 10 * k;
      return {
        len, out: h + 1, inn: h + 1,
        draw: (c, P, o) => {
          poly(c, [P(0, -h), P(len, -h), P(len, h), P(0, h)], PAPER, COLORS.ink, W(o));
          line(c, [P(0, 0), P(len, 0)], COLORS.ink, W(o) * 0.8);
        },
      };
    }
    case "ammeter":
    case "voltmeter":
    case "motor": {
      const R = 21 * k;
      return {
        len: 2 * R, out: R, inn: R, letter: p.type === "ammeter" ? "A" : p.type === "voltmeter" ? "V" : "M",
        draw: (c, P, o) => ring(c, P(R, 0), R, PAPER, COLORS.ink, W(o)),
      };
    }
    case "buzzer": {
      // The dome on a flat base, its two leads stepping up from the wire.
      const len = 44 * k;
      const base = 10 * k;
      const R = 18 * k;
      return {
        len, out: base + R + 1, inn: 2,
        draw: (c, P, o) => {
          line(c, [P(0, 0), P(12 * k, 0), P(12 * k, base)], COLORS.ink, W(o));
          line(c, [P(len, 0), P(len - 12 * k, 0), P(len - 12 * k, base)], COLORS.ink, W(o));
          const dome: Pt[] = Array.from({ length: 25 }, (_, i) => P(len / 2 + R * Math.cos((Math.PI * i) / 24), base + R * Math.sin((Math.PI * i) / 24)));
          poly(c, dome, o.lit ? tint(COLORS.gold, 0.6) : COLORS.box, COLORS.ink, W(o));
          line(c, [P(len / 2 - R - 2 * k, base), P(len / 2 + R + 2 * k, base)], COLORS.ink, W(o));
        },
      };
    }
  }
}

/** The ground (earth) symbol hanging down from `at`: a short lead, then three bars getting shorter. */
export function drawGround(c: CanvasRenderingContext2D, at: Pt, k: number): void {
  const w = Math.max(2, 3 * k);
  const top = at[1] + 14 * k;
  line(c, [at, [at[0], top]], COLORS.ink, w);
  [16, 10.5, 5].forEach((half, i) => line(c, [[at[0] - half * k, top + i * 7 * k], [at[0] + half * k, top + i * 7 * k]], COLORS.ink, w));
}
/** How far the ground symbol reaches below its point, and its half width. */
export const GROUND = { depth: 30, half: 17 } as const;
