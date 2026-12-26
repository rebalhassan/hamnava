// A firm's short-run cost curves from one cubic total cost, so MC cuts AVC and ATC exactly at their minimums.
// With a price it becomes the perfectly competitive firm: P = MR, output where MC = MR, profit or loss shaded.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type TextBox, COLORS, drawLabel, line, partial, tint, union } from "../../../kit";
import { area, axisStrokes, dashed, dot, drawAxes, flag, frame, num, options, settle, stage, str, ticks } from "./graph";

export const card: AssetCard = {
  id: "cost-curves",
  call: "kit.costCurves",
  mode: "2d",
  kind: "part",
  domain: "economics",
  summary: "A firm's cost curves: MC cutting ATC and AVC at their minimums; with a price, profit or loss at MC = MR.",
  aliases: ["marginal cost", "average total cost", "average variable cost", "cost curves", "MC ATC AVC", "shutdown point", "break-even point", "profit maximisation", "perfect competition firm"],
  answers: [
    "why does marginal cost go through the lowest point of average cost",
    "how much should a business produce to make the most profit",
    "when should a firm shut down instead of producing at a loss",
    "why does it get cheaper per unit to make more, then dearer",
  ],
  anchors: [
    { name: "mc", note: "on the marginal cost curve, rising part" },
    { name: "atc", note: "on the average total cost curve" },
    { name: "avc", note: "on the average variable cost curve" },
    { name: "afc", note: "on the average fixed cost curve (on ATC's left part when AFC is not drawn)" },
    { name: "minAtc", note: "lowest ATC, where MC cuts it: the break-even point" },
    { name: "minAvc", note: "lowest AVC, where MC cuts it: the shutdown point" },
    { name: "minMc", note: "lowest MC, where diminishing returns set in" },
    { name: "profitMax", note: "where MC = MR (the price line), the output that maximises profit (minAtc without a price)" },
    { name: "priceLine", note: "on the P = MR line (minAtc without a price)" },
    { name: "profit", note: "inside the shaded profit or loss box (minAtc without a price)" },
    { name: "costAxis", note: "the vertical cost and price axis" },
    { name: "quantityAxis", note: "the horizontal output axis" },
  ],
  params: [
    { name: "price", note: "market price for a price-taking firm: draws P = MR, output where MC = MR, and shades profit (above ATC) or loss", range: [4.5, 20] },
    { name: "afc", note: "true also draws average fixed cost (AFC = ATC - AVC)", default: "false" },
    { name: "good", note: "what the firm makes, for the output axis: 'bikes' gives 'Output of bikes'" },
  ],
  facts: "From TC = 20 + 12q - 2.4q^2 + 0.24q^3: AVC min 6 at q = 5; ATC min about 9.6 at q about 6.1; MC min 4 at q about 3.3. MC is U-shaped and cuts AVC and ATC at their lowest points; the gap ATC - AVC is AFC, which shrinks as output grows. Price above min ATC: profit; between min AVC and min ATC: loss but keep producing; below min AVC: shut down.",
  example: "const f = kit.costCurves(); kit.leader('MC cuts ATC at its lowest point', f + '.minAtc')",
};

/** Total cost TC = F + A q - B q^2 + C q^3. */
const [F, A, B, C] = [20, 12, 2.4, 0.24];
const [XMAX, YMAX] = [10.5, 20];
const QEND = 10;

export const avc = (q: number): number => A - B * q + C * q * q;
export const afc = (q: number): number => F / q;
export const atc = (q: number): number => afc(q) + avc(q);
export const mc = (q: number): number => A - 2 * B * q + 3 * C * q * q;

/** The lowest point [q, cost] of `fn` over (lo, hi), by golden-section search (the curves here are U-shaped). */
export function lowest(fn: (q: number) => number, lo = 0.3, hi = QEND): Pt {
  const g = (Math.sqrt(5) - 1) / 2;
  let [a, b] = [lo, hi];
  for (let i = 0; i < 100; i++) {
    const [x1, x2] = [b - g * (b - a), a + g * (b - a)];
    if (fn(x1) < fn(x2)) b = x2; else a = x1;
  }
  const q = (a + b) / 2;
  return [q, fn(q)];
}

/** Where MC meets a price on its rising part: the output a price taker chooses. */
export function supplyAt(price: number): number {
  // Rising part of MC: q above MC's minimum B / (3C).
  const q0 = B / (3 * C);
  const disc = (2 * B) ** 2 - 4 * 3 * C * (A - price);
  return disc < 0 ? q0 : (2 * B + Math.sqrt(disc)) / (6 * C);
}

const OWN = ["price", "afc", "good"];

export function costCurves(kit: Kit, raw?: unknown): string {
  const o = options(raw, "kit.costCurves", OWN, "{price: 14}");
  const place = o as Place;
  const minAvc = lowest(avc);
  const minAtc = lowest(atc);
  const minMc = lowest(mc);
  let price: number | null = null;
  if (o.price !== undefined && o.price !== null && o.price !== false) {
    price = num(o.price, "price", 4.5, YMAX, 14);
    if (price < minAvc[1]) {
      throw new Error(`at a price of ${price} the firm cannot even cover its variable costs (lowest AVC is ${minAvc[1].toFixed(1)}), so it shuts down and makes nothing: pass a price of at least ${Math.ceil(minAvc[1] * 10) / 10}, like price: 8 for a loss it rides out or price: 14 for a profit`);
    }
  }
  const showAfc = flag(o.afc, "afc", false);
  const good = o.good === undefined ? "" : str(o.good, "good", "bikes", 24);
  const [cMc, cAtc, cAvc, cAfc] = [COLORS.red, COLORS.blue, COLORS.teal, COLORS.grey];

  return kit.add("costCurves", [raw], place, 3, (r) => {
    const fsGuess = Math.round(Math.min(26, Math.max(18, Math.min(r.w, r.h) / 20)));
    const wide = (s: string, size: number): number => kit.text(kit.measure, s, 0, 0, { size, weight: 700 }).rect.w;
    const right = wide("ATC", fsGuess + 2) + 16;
    // The price is named "P = MR" on the axis, so the right side stays free for leaders.
    const left = price === null ? undefined : wide("P = MR", fsGuess) + 16;
    const f = frame(kit, r, { xMax: XMAX, yMax: YMAX, xName: good ? `Output of ${good}` : "Output", yName: "Cost and price", aspect: 1.15, right, left });
    const { X, Y, fs, box } = f;
    const at = ([q, v]: Pt): Pt => [X(q), Y(v)];
    // Each curve sampled where it stays on the graph.
    const trace = (fn: (q: number) => number, from: number): Pt[] => {
      const pts: Pt[] = [];
      for (let i = 0; i <= 200; i++) {
        const q = from + ((QEND - from) * i) / 200;
        const v = fn(q);
        if (v <= YMAX * 0.97 && v >= 0) pts.push(at([q, v]));
        else if (pts.length > 0) break;
      }
      return pts;
    };
    const curves: { name: string; fn: (q: number) => number; pts: Pt[]; color: string }[] = [
      { name: "AVC", fn: avc, pts: trace(avc, 0.25), color: cAvc },
      { name: "ATC", fn: atc, pts: [], color: cAtc },
      { name: "MC", fn: mc, pts: trace(mc, 0.25), color: cMc },
    ];
    // ATC starts high off the top: begin where it first comes into the graph.
    let qa = 0.4;
    while (atc(qa) > YMAX * 0.97 && qa < 3) qa += 0.01;
    curves[1].pts = trace(atc, qa);
    if (showAfc) {
      let qf = 0.4;
      while (afc(qf) > YMAX * 0.97) qf += 0.01;
      curves.push({ name: "AFC", fn: afc, pts: trace(afc, qf), color: cAfc });
    }
    // Names at each curve's last point: MC at the top, the averages at the right.
    const names: TextBox[] = curves.map((k) => {
      const [x, y] = k.pts[k.pts.length - 1];
      const top = y < box.y + fs * 2;
      return kit.text(kit.measure, k.name, top ? x : x + 10, top ? y - fs * 0.8 : y, { size: fs + 2, weight: 700, color: k.color, align: top ? "center" : "left" });
    });
    settle(names, f.names);

    // The firm's choice at the price, and its profit (or loss) box: (P - ATC) x q.
    let choice: { q: number; cost: number; box: Pt[] } | null = null;
    if (price !== null) {
      const q = supplyAt(price);
      const cost = atc(q);
      choice = { q, cost, box: [at([0, price]), at([q, price]), at([q, cost]), at([0, cost])] };
    }
    const qTicks = choice ? [{ v: choice.q, text: "q*", rank: 0 }] : [];
    const pTicks = choice ? [{ v: price as number, text: "P = MR", rank: 0, color: COLORS.purple }, { v: choice.cost, text: "ATC", rank: 1 }] : [];
    const tickTexts = [...ticks(kit, f, "x", qTicks), ...ticks(kit, f, "y", pTicks)];
    // "profit" or "loss" in the box, at its middle height, in the widest stretch no curve crosses.
    let profitText: TextBox | null = null;
    let profitAt: Pt = at(minAtc);
    if (choice) {
      const gain = (price as number) >= choice.cost;
      const mid = ((price as number) + choice.cost) / 2;
      const cuts = [0, choice.q];
      for (const k of curves) {
        for (let i = 1; i <= 400; i++) {
          const [qa, qb] = [(choice.q * (i - 1)) / 400, (choice.q * i) / 400];
          if (qa > 0.2 && (k.fn(qa) - mid) * (k.fn(qb) - mid) <= 0) cuts.push(qb);
        }
      }
      cuts.sort((a, b) => a - b);
      let [lo, hi] = [0, 0];
      for (let i = 1; i < cuts.length; i++) if (cuts[i] - cuts[i - 1] > hi - lo) [lo, hi] = [cuts[i - 1], cuts[i]];
      profitAt = [X((lo + hi) / 2), Y(mid)];
      const color = gain ? COLORS.green : COLORS.red;
      const t = kit.text(kit.measure, gain ? "profit" : "loss", profitAt[0], profitAt[1], { size: Math.max(16, fs - 2), weight: 700, color, on: tint(color, 0.75) });
      if (t.rect.w + 14 <= X(hi) - X(lo) && t.rect.h + 6 <= Math.abs(Y(choice.cost) - Y(price as number))) profitText = t;
    }

    const on = (fn: (q: number) => number, q: number): Pt => at([q, fn(q)]);
    const anchors: Record<string, Pt> = {
      mc: on(mc, 7.2),
      atc: on(atc, 8.6),
      avc: on(avc, 8.6),
      afc: showAfc ? on(afc, 4) : on(atc, Math.max(qa + 0.4, 2)),
      minAtc: at(minAtc),
      minAvc: at(minAvc),
      minMc: at(minMc),
      profitMax: choice ? at([choice.q, price as number]) : at(minAtc),
      priceLine: choice ? at([choice.q * 0.35, price as number]) : at(minAtc),
      profit: profitAt,
      costAxis: [box.x, Y(YMAX * 0.6)],
      quantityAxis: [X(XMAX * 0.6), box.y + box.h],
    };
    const texts = [...f.names, ...names, ...tickTexts, ...(profitText ? [profitText] : [])];
    // Every line drawn, so notes may sit in the graph's empty space without covering one.
    const strokes: Pt[][] = [...axisStrokes(f), ...curves.map((k) => k.pts)];
    if (choice) {
      const y = Y(price as number);
      strokes.push([[box.x, y], [box.x + box.w, y]], [at([choice.q, price as number]), [X(choice.q), box.y + box.h]], [[box.x, Y(choice.cost)], at([choice.q, choice.cost])]);
    }

    return {
      bounds: union([box, ...texts.map((t) => t.rect)]), texts, anchors, strokes,
      draw: (c, p) => {
        const axes = stage(p, 0, 0.12);
        drawAxes(c, f, axes);
        for (const t of f.names) drawLabel(c, t, axes);
        if (choice) {
          const gain = (price as number) >= choice.cost;
          area(c, choice.box, tint(gain ? COLORS.green : COLORS.red, 0.6), 0.75 * stage(p, 0.8, 1));
        }
        curves.forEach((k, i) => {
          const s = stage(p, 0.1 + i * 0.1, 0.5 + i * 0.1);
          line(c, partial(k.pts, s), k.color, 4);
          drawLabel(c, names[i], s);
        });
        const mins = stage(p, 0.65, 0.8);
        if (mins > 0) {
          for (const m of [minAvc, minAtc]) dot(c, at(m), COLORS.ink, 6.5 * mins);
        }
        if (choice) {
          const k = stage(p, 0.7, 0.9);
          const y = Y(price as number);
          line(c, partial([[box.x, y], [box.x + box.w, y]], k), COLORS.purple, 3);
          if (k > 0) {
            c.save();
            c.globalAlpha = k;
            dashed(c, [at([choice.q, price as number]), [X(choice.q), box.y + box.h]], COLORS.ink);
            dashed(c, [[box.x, Y(choice.cost)], at([choice.q, choice.cost])], COLORS.grey);
            c.restore();
            dot(c, at([choice.q, price as number]), COLORS.ink, 7 * k);
          }
          for (const t of tickTexts) drawLabel(c, t, k);
          if (profitText) drawLabel(c, profitText, stage(p, 0.85, 1));
        }
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: costCurves,
  gallery: [
    "kit.costCurves({price: 15, good: 'bikes'})",
    "kit.costCurves({price: 8, afc: true})",
    "kit.costCurves({afc: true, slot: 'left-half'}); kit.costCurves({price: 12, slot: 'right-half'})",
    "const f = kit.costCurves({price: 14}); kit.title('How a price taker picks output'); kit.leader('MC = MR: best output', f + '.profitMax'); kit.leader('shutdown point', f + '.minAvc'); kit.leader('break-even point', f + '.minAtc')",
  ],
};
