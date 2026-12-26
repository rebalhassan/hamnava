// A state machine: states as circles (pills for long names), labelled transitions as arrows, an initial arrow,
// double rings for accepting states, self-loops, and two curved arrows for a pair that goes both ways. Laid out
// on a ring (or a row for a chain), with each label placed where it touches no line, state or other label.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Pt, type Rect, type TextBox, COLORS, PAPER, drawLabel, paint, clamp01, tint } from "../../../kit";
import {
  anchorKey, arrowPath, choice, fitLines, isObj, lineHits, lookup, onlyKeys, options, place, quad, rectPts, rectsMeet, solid, text,
} from "./common";

export const card: AssetCard = {
  id: "state-machine",
  call: "kit.stateMachine",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A state machine: states, labelled transitions, a start arrow, double-ringed accepting states and self-loops.",
  aliases: ["state machine", "finite state machine", "fsm", "state diagram", "automaton", "dfa", "finite automaton", "state transition diagram", "states and transitions"],
  answers: [
    "how does a traffic light know what colour comes next",
    "how does a vending machine keep track of my coins",
    "what is a finite state machine",
    "how does a connection go from closed to open and back",
  ],
  anchors: [
    { name: "state1", note: "states by number in the order given; each also answers to its own name ('Red', 'Idle'), pinned just inside its top" },
    { name: "state2", note: "the second state" },
    { name: "t1", note: "each transition arrow by number in the order given, at its middle" },
    { name: "start", note: "the tail of the start arrow" },
  ],
  params: [
    { name: "transitions", note: "1 to 16: 'Red -> Green: timer', ['Red', 'Green', 'timer'] or {from, to, label}; from = to is a self-loop" },
    { name: "states", note: "2 to 8 names; left out, they come from the transitions in order" },
    { name: "start", note: "the initial state", default: "the first state" },
    { name: "accept", note: "accepting (final) states, drawn with a double ring" },
    { name: "current", note: "a state to fill, as the one the machine is in now" },
    { name: "layout", note: "'auto', 'ring' or 'row'", default: "auto: a row for a simple chain, else a ring" },
  ],
  facts: "A machine is in exactly one state; a transition fires on its labelled event and moves it to the arrow's head. Accepting states (double ring) are where an input may end.",
  example: "const m = kit.stateMachine({transitions: ['Red -> Green: timer', 'Green -> Yellow: timer', 'Yellow -> Red: timer'], current: 'Green'}); kit.leader('cars may go', m + '.Green')",
};

interface Tr { from: number; to: number; label: string }
const USAGE = "kit.stateMachine({transitions: ['Idle -> Paid: coin', 'Paid -> Idle: push'], start: 'Idle'})";
const ARROW = /^\s*(.+?)\s*(?:-->|->|=>|→)\s*(.+?)\s*(?::\s*(.*))?$/;

function readTransitions(v: unknown): { f: string; t: string; label: string }[] {
  if (!Array.isArray(v) || v.length === 0) throw new Error(`transitions must be a list: ${USAGE}`);
  if (v.length > 16) throw new Error("at most 16 transitions fit: merge some, like 'coin, card'");
  return v.map((x) => {
    let f: unknown;
    let t: unknown;
    let label: unknown = "";
    if (typeof x === "string") {
      const hit = ARROW.exec(x);
      if (!hit) throw new Error(`"${x}" is not a transition: write 'Red -> Green: timer'`);
      [f, t, label] = [hit[1], hit[2], hit[3] ?? ""];
    } else if (Array.isArray(x)) [f, t, label] = x;
    else if (isObj(x)) {
      f = x.from ?? x.source;
      t = x.to ?? x.target;
      label = x.label ?? x.on ?? x.event ?? x.input ?? x.when ?? "";
    }
    const [a, b] = [text(f), text(t)];
    if (a === undefined || b === undefined) throw new Error(`each transition names two states: 'Red -> Green: timer' or {from: 'Red', to: 'Green', label: 'timer'}`);
    return { f: a, t: b, label: text(label) ?? "" };
  });
}

const nameList = (v: unknown, what: string): string[] => {
  const list = Array.isArray(v) ? v : [v];
  return list.map((x) => {
    const s = text(x) ?? (isObj(x) ? text(x.name ?? x.label) : undefined);
    if (s === undefined) throw new Error(`${what} takes state names, like ['Done']`);
    return s;
  });
};

/** States in breadth-first order from the start, then any the start cannot reach. */
export function order(n: number, start: number, trs: Tr[]): number[] {
  const out = [start];
  for (let k = 0; k < out.length; k++) {
    for (const t of trs) if (t.from === out[k] && !out.includes(t.to)) out.push(t.to);
  }
  for (let i = 0; i < n; i++) if (!out.includes(i)) out.push(i);
  return out;
}

interface State { name: string; at: Pt; rx: number; ry: number; texts: TextBox[] }
interface Edge { trs: number[]; pts: Pt[]; label: string; text: TextBox[]; mid: Pt; self: boolean }

const inEllipse = (s: State, p: Pt, pad: number): boolean => ((p[0] - s.at[0]) / (s.rx + pad)) ** 2 + ((p[1] - s.at[1]) / (s.ry + pad)) ** 2 <= 1;
const stateRect = (s: State, pad = 0): Rect => ({ x: s.at[0] - s.rx - pad, y: s.at[1] - s.ry - pad, w: 2 * (s.rx + pad), h: 2 * (s.ry + pad) });

/** The polyline cut where it leaves `a` and where it reaches `b`. */
function clip(pts: Pt[], a: State, b: State): Pt[] {
  let i = 0;
  while (i < pts.length - 1 && inEllipse(a, pts[i], 3)) i++;
  let j = pts.length - 1;
  while (j > i && inEllipse(b, pts[j], 3)) j--;
  return pts.slice(Math.max(0, i - 0), j + 1);
}

export function stateMachine(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  const a = options(o, more, USAGE);
  onlyKeys(a, ["states", "transitions", "start", "initial", "accept", "accepting", "final", "current", "layout"], "stateMachine");
  if (a.transitions === undefined) throw new Error(`stateMachine needs transitions: ${USAGE}`);
  const raw = readTransitions(a.transitions);
  let names: string[];
  if (a.states !== undefined) {
    if (!Array.isArray(a.states)) throw new Error("states is a list of names: states: ['Idle', 'Paid']");
    names = nameList(a.states, "states");
  } else {
    names = [];
    for (const t of raw) for (const s of [t.f, t.t]) if (!names.some((x) => x.toLowerCase() === s.toLowerCase())) names.push(s);
  }
  if (names.length < 2) throw new Error("a state machine needs at least 2 states");
  if (names.length > 8) throw new Error("at most 8 states fit: leave out the rare ones");
  const dup = names.find((x, i) => names.indexOf(x) !== i);
  if (dup) throw new Error(`the state "${dup}" is listed twice`);
  const trs: Tr[] = raw.map((t) => ({ from: names.indexOf(lookup(t.f, names, "state")), to: names.indexOf(lookup(t.t, names, "state")), label: t.label }));
  const startName = text(a.start ?? a.initial);
  const start = startName === undefined ? 0 : names.indexOf(lookup(startName, names, "state"));
  const acceptRaw = a.accept ?? a.accepting ?? a.final;
  const accept = new Set(acceptRaw === undefined ? [] : nameList(acceptRaw, "accept").map((s) => names.indexOf(lookup(s, names, "state"))));
  const currentName = text(a.current);
  const current = currentName === undefined ? -1 : names.indexOf(lookup(currentName, names, "state"));
  const ord = order(names.length, start, trs);
  const pos = new Map(ord.map((s, i) => [s, i]));
  const chain = trs.every((t) => t.from === t.to || Math.abs((pos.get(t.from) ?? 0) - (pos.get(t.to) ?? 0)) === 1);
  const layoutIn = choice(a.layout, ["auto", "ring", "circle", "row"] as const, "auto", "layout");
  const layout = layoutIn === "auto" ? (chain || names.length === 2 ? "row" : "ring") : layoutIn === "circle" ? "ring" : layoutIn;
  const accent = paint(typeof a.color === "string" ? a.color : undefined, "teal");

  return kit.add("stateMachine", [a], place(a), 1.6, (r) => {
    const n = names.length;
    // State size from the room each state has.
    const spacing = layout === "row" ? r.w / n : Math.min(r.w, r.h * (n >= 6 ? 2.6 : 1.9)) * Math.sin(Math.PI / n);
    const R = Math.max(26, Math.min(50, spacing * 0.26, r.h * 0.13));
    const size = Math.max(16, Math.min(24, R * 0.5));
    const sized = names.map((nm) => {
      const texts = fitLines(kit, nm, 0, 0, Math.max(R * 2.6, Math.min(spacing * 0.75, 190)) - 16, R * 1.6, { size, weight: 700, maxLines: 2, on: PAPER });
      const tw = Math.max(...texts.map((t) => t.rect.w));
      const th = texts.length * texts[0].rect.h;
      return { nm, texts, rx: Math.max(R, tw / 2 + 16), ry: Math.max(R * (texts.length > 1 ? 0.9 : 1), th / 2 + 10) };
    });
    const maxRx = Math.max(...sized.map((s) => s.rx));
    const [cx, cy] = [r.x + r.w / 2, r.y + r.h / 2];
    const spots: Pt[] = new Array(n);
    let outward: Pt[] = [];
    if (layout === "row") {
      // The start arrow comes in from the left of the row: keep room for it on the board.
      const lead = 64;
      const step = Math.min(300, (r.w - 2 * maxRx - 40 - lead) / Math.max(1, n - 1));
      const x0 = cx + lead / 2 - (step * (n - 1)) / 2;
      ord.forEach((s, i) => { spots[s] = [x0 + i * step, cy]; });
      outward = names.map(() => [0, -1] as Pt);
    } else {
      // Room outside the ring for self-loops only when there are any.
      const loops = trs.some((t) => t.from === t.to);
      const maxRy = Math.max(...sized.map((s) => s.ry));
      const ry = Math.max(60, r.h / 2 - maxRy - (loops ? 58 : 26));
      const rx = Math.max(80, Math.min(r.w / 2 - maxRx - (loops ? 70 : 34), ry * (n >= 6 ? 2.6 : n === 5 ? 2.1 : 1.7)));
      ord.forEach((s, i) => {
        const ang = Math.PI + (i / n) * Math.PI * 2;
        spots[s] = [cx + rx * Math.cos(ang), cy + ry * Math.sin(ang)];
      });
      outward = names.map((_, s) => {
        const d: Pt = [spots[s][0] - cx, spots[s][1] - cy];
        const l = Math.hypot(d[0], d[1]) || 1;
        return [d[0] / l, d[1] / l];
      });
    }
    const states: State[] = sized.map((s, i) => {
      const texts = s.texts.map((t) => ({ ...t, rect: { ...t.rect, x: t.rect.x + spots[i][0], y: t.rect.y + spots[i][1] } }));
      return { name: s.nm, at: spots[i], rx: s.rx, ry: s.ry, texts };
    });
    const boxes = states.map((s) => stateRect(s, 4));

    // Group transitions: one arrow per ordered pair (labels joined), self-loops apart.
    const groups = new Map<string, number[]>();
    trs.forEach((t, i) => groups.set(`${t.from}>${t.to}`, [...(groups.get(`${t.from}>${t.to}`) ?? []), i]));
    const edges: Edge[] = [];
    const lines: Pt[][] = [];
    for (const [key, idx] of groups) {
      const [f, t] = key.split(">").map(Number);
      const label = [...new Set(idx.map((i) => trs[i].label).filter(Boolean))].join(", ");
      if (f === t) {
        edges.push({ trs: idx, pts: loop(states[f], outward[f]), label, text: [], mid: [0, 0], self: true });
        continue;
      }
      const both = groups.has(`${t}>${f}`);
      const [A, B] = [states[f], states[t]];
      const d = Math.hypot(B.at[0] - A.at[0], B.at[1] - A.at[1]) || 1;
      const nrm: Pt = [(B.at[1] - A.at[1]) / d, -(B.at[0] - A.at[0]) / d];
      const curve = (bulge: number): Pt[] => {
        const ctrl: Pt = [(A.at[0] + B.at[0]) / 2 + nrm[0] * bulge * d * 2, (A.at[1] + B.at[1]) / 2 + nrm[1] * bulge * d * 2];
        return clip(quad(A.at, ctrl, B.at, 60), A, B);
      };
      const clear = (pts: Pt[]): boolean => states.every((s, i) => i === f || i === t || !pts.some((p) => inEllipse(s, p, 12)));
      let tries: number[];
      if (layout === "row") {
        const span = (pos.get(t) ?? 0) - (pos.get(f) ?? 0);
        // Forward arcs above, backward arcs below (the normal of a backward edge already points down).
        tries = Math.abs(span) === 1 && !both ? [0] : [0.14 + 0.06 * Math.abs(span), 0.24, 0.32];
      } else {
        tries = both ? [0.13, 0.2, -0.13] : [0, 0.12, -0.12, 0.22, -0.22, 0.32, -0.32];
      }
      let pts = curve(tries[0]);
      for (const b of tries) { const c = curve(b); if (clear(c)) { pts = c; break; } }
      edges.push({ trs: idx, pts, label, text: [], mid: [0, 0], self: false });
    }
    for (const e of edges) lines.push(e.pts);

    // The start arrow, from outside toward the start state, where it crosses nothing.
    const S = states[start];
    const out = outward[start];
    const dirs: Pt[] = [layout === "row" ? [-1, 0] : out, [-1, 0], [0, -1], [0, 1], [1, 0]];
    const startPts = (dir: Pt): Pt[] => {
      const k = 1 / Math.sqrt((dir[0] / S.rx) ** 2 + (dir[1] / S.ry) ** 2);
      const tip: Pt = [S.at[0] + dir[0] * (k + 3), S.at[1] + dir[1] * (k + 3)];
      return [[tip[0] + dir[0] * 56, tip[1] + dir[1] * 56], tip];
    };
    const startOk = (pts: Pt[]): boolean => !lines.some((l) => l.some((p) => Math.hypot(p[0] - pts[0][0], p[1] - pts[0][1]) < 26 || Math.hypot(p[0] - (pts[0][0] + pts[1][0]) / 2, p[1] - (pts[0][1] + pts[1][1]) / 2) < 14));
    const startDir = dirs.find((d) => startOk(startPts(d))) ?? dirs[0];
    const initial = startPts(startDir);
    lines.push(initial);

    // Labels: along each arrow, beside it on either side, touching no state, line or earlier label.
    const placed: Rect[] = [];
    const labelSize = Math.max(16, Math.min(22, R * 0.46));
    // How many things a label at `rect` would touch: states and other labels count most.
    const clashes = (rect: Rect): number => boxes.filter((b) => rectsMeet(b, rect, 2)).length * 3 + placed.filter((p) => rectsMeet(p, rect, 4)).length * 3
      + lines.filter((l) => lineHits(l, rect, 3)).length
      + (rect.x >= r.x - 40 && rect.x + rect.w <= r.x + r.w + 40 && rect.y >= r.y - 30 && rect.y + rect.h <= r.y + r.h + 30 ? 0 : 5);
    // In a row, a label above a short arrow wraps to the gap between the two states it sits between.
    const gap = layout === "row" && n > 1
      ? Math.min(...states.slice(1).map((_, i) => Math.abs(states[ord[i + 1]].at[0] - states[ord[i]].at[0]) - states[ord[i + 1]].rx - states[ord[i]].rx))
      : Infinity;
    const labelWidth = Math.max(90, Math.min(220, gap + 40));
    for (const e of edges) {
      const ts0 = e.label ? fitLines(kit, e.label, 0, 0, labelWidth, labelSize * 2.6, { size: labelSize, weight: 600, maxLines: 2, color: COLORS.ink }) : [];
      const fs = e.self ? [0.5] : [0.5, 0.4, 0.6, 0.3, 0.7, 0.22, 0.78];
      let best: { ts: TextBox[]; mid: Pt } | null = null;
      let fallback: { ts: TextBox[]; mid: Pt; bad: number } | null = null;
      for (const f of fs) {
        const k = Math.min(e.pts.length - 2, Math.max(0, Math.round(f * (e.pts.length - 1))));
        const [p, q] = [e.pts[k], e.pts[k + 1] ?? e.pts[k]];
        const dl = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1;
        const nrm: Pt = [(q[1] - p[1]) / dl, -(q[0] - p[0]) / dl];
        const sides: Pt[] = e.self ? [outward[trs[e.trs[0]].from]] : [nrm, [-nrm[0], -nrm[1]]];
        if (!ts0.length) { best = { ts: [], mid: p }; break; }
        const w = Math.max(...ts0.map((t) => t.rect.w));
        const h = ts0.length * ts0[0].rect.h;
        for (const sd of sides) {
          const off = Math.abs(sd[0]) * (w / 2) + Math.abs(sd[1]) * (h / 2) + 7;
          const c: Pt = [p[0] + sd[0] * off, p[1] + sd[1] * off];
          const ts = ts0.map((t, i) => ({ ...t, rect: { ...t.rect, x: c[0] - t.rect.w / 2, y: c[1] - h / 2 + i * t.rect.h } }));
          const rect: Rect = { x: c[0] - w / 2, y: c[1] - h / 2, w, h };
          const bad = clashes(rect);
          if (!fallback || bad < fallback.bad) fallback = { ts, mid: p, bad };
          if (bad === 0) { best = { ts, mid: p }; break; }
        }
        if (best) break;
      }
      const pick = best ?? fallback ?? { ts: [], mid: e.pts[Math.floor(e.pts.length / 2)] };
      e.text = pick.ts;
      e.mid = e.self ? e.pts[Math.floor(e.pts.length / 2)] : pick.mid;
      if (pick.ts.length) placed.push({ x: Math.min(...pick.ts.map((t) => t.rect.x)), y: pick.ts[0].rect.y, w: Math.max(...pick.ts.map((t) => t.rect.w)), h: pick.ts.length * pick.ts[0].rect.h });
    }
    const startText = kit.text(kit.measure, "start", initial[0][0] + startDir[0] * 30, initial[0][1] + startDir[1] * 18, { size: 20, weight: 600, color: COLORS.grey });
    const texts = [...states.flatMap((s) => s.texts), ...edges.flatMap((e) => e.text), startText];
    const anchors: Record<string, Pt> = { start: initial[0] };
    const pin = (s: State): Pt => [s.at[0], s.at[1] - s.ry + Math.min(10, s.ry * 0.3)];
    states.forEach((s, i) => { anchors[`state${i + 1}`] = pin(s); });
    states.forEach((s) => { const k = anchorKey(s.name); if (!(k in anchors)) anchors[k] = pin(s); });
    trs.forEach((_, i) => { const e = edges.find((x) => x.trs.includes(i)); if (e) anchors[`t${i + 1}`] = e.mid; });
    const all = [...states.flatMap((s) => rectPts(stateRect(s))), ...edges.flatMap((e) => e.pts), ...initial, ...texts.flatMap((t) => rectPts(t.rect))];
    const xs = all.map((p) => p[0]);
    const ys = all.map((p) => p[1]);
    return {
      bounds: { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) },
      texts, anchors,
      strokes: [...states.flatMap((s) => solid(stateRect(s))), ...edges.map((e) => e.pts), initial],
      draw: (c, p) => {
        const k0 = clamp01(p / 0.35);
        states.forEach((s, i) => {
          c.globalAlpha = k0;
          const on = i === current;
          const ring = (dr: number, fill: string | null, width: number): void => {
            c.beginPath();
            c.ellipse(s.at[0], s.at[1], s.rx - dr, s.ry - dr, 0, 0, Math.PI * 2);
            if (fill) { c.fillStyle = fill; c.fill(); }
            c.strokeStyle = on ? tint(accent, -0.2) : COLORS.ink;
            c.lineWidth = width;
            c.stroke();
          };
          ring(0, on ? tint(accent, 0.55) : tint(accent, 0.86), 3);
          if (accept.has(i)) ring(6, null, 2.5);
          c.globalAlpha = 1;
          for (const t of s.texts) drawLabel(c, t, k0);
        });
        arrowPath(c, initial, clamp01((p - 0.3) / 0.15), COLORS.ink, 3, { size: 14 });
        drawLabel(c, startText, clamp01((p - 0.3) / 0.15));
        edges.forEach((e, i) => {
          const k = clamp01((p - 0.35 - (i / edges.length) * 0.5) / 0.15);
          if (k <= 0) return;
          arrowPath(c, e.pts, k, COLORS.ink, 2.5, { size: 13 });
          for (const t of e.text) drawLabel(c, t, k);
        });
      },
    };
  }, "full");
}

/** A loop out of the state's outward side and back. */
function loop(s: State, out: Pt): Pt[] {
  const ang = Math.atan2(out[1], out[0]);
  const at = (a: number, k: number): Pt => [s.at[0] + Math.cos(a) * s.rx * k, s.at[1] + Math.sin(a) * s.ry * k];
  const [p0, p3] = [at(ang - 0.5, 1.02), at(ang + 0.5, 1.04)];
  const L = Math.max(s.rx, s.ry) * 1.25 + 26;
  const c1: Pt = [p0[0] + Math.cos(ang - 0.9) * L, p0[1] + Math.sin(ang - 0.9) * L];
  const c2: Pt = [p3[0] + Math.cos(ang + 0.9) * L, p3[1] + Math.sin(ang + 0.9) * L];
  return Array.from({ length: 41 }, (_, i) => {
    const t = i / 40;
    const u = 1 - t;
    return [u ** 3 * p0[0] + 3 * u * u * t * c1[0] + 3 * u * t * t * c2[0] + t ** 3 * p3[0], u ** 3 * p0[1] + 3 * u * u * t * c1[1] + 3 * u * t * t * c2[1] + t ** 3 * p3[1]] as Pt;
  });
}

export const asset: Asset2d = {
  card,
  build: stateMachine,
  gallery: [
    "kit.title('A vending machine'); kit.stateMachine({transitions: ['Idle -> Has coin: insert coin', 'Has coin -> Has coin: insert coin', 'Has coin -> Vending: press button', 'Vending -> Idle: drink drops', 'Has coin -> Idle: refund'], start: 'Idle'})",
    "kit.stateMachine({transitions: ['CLOSED -> LISTEN: listen', 'LISTEN -> SYN RECEIVED: get SYN', 'CLOSED -> SYN SENT: connect', 'SYN SENT -> ESTABLISHED: get SYN+ACK', 'SYN RECEIVED -> ESTABLISHED: get ACK', 'ESTABLISHED -> FIN WAIT: close', 'FIN WAIT -> CLOSED: get ACK + FIN', 'ESTABLISHED -> CLOSE WAIT: get FIN', 'CLOSE WAIT -> CLOSED: close'], start: 'CLOSED', layout: 'ring'})",
    "const m = kit.stateMachine({transitions: ['q0 -> q1: 1', 'q1 -> q0: 1', 'q0 -> q0: 0', 'q1 -> q1: 0'], accept: 'q0', slot: 'left-half'}); kit.caption('It accepts strings with an even number of 1s.'); kit.leader('accepting: even so far', m + '.q0', {side: 'below'})",
    "kit.stateMachine({transitions: ['Locked -> Unlocked: coin', 'Unlocked -> Locked: push'], current: 'Locked', slot: 'center'})",
    "const m = kit.stateMachine({transitions: ['Draft -> Review: submit', 'Review -> Draft: changes asked', 'Review -> Published: approve', 'Published -> Archived: retire'], accept: ['Archived']}); kit.leader('a writer edits here', m + '.Draft'); kit.leader('only editors can approve', m + '.t3'); kit.leader('kept but hidden', m + '.Archived')",
  ],
};
