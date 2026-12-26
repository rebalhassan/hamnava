// The production possibility frontier: a quarter ellipse bowed out from the origin, so each extra unit of one
// good costs more and more of the other. Points inside waste resources; points outside cannot be reached yet.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Place, type Pt, type TextBox, COLORS, arrowLine, drawLabel, line, partial, tint, union } from "../../../kit";
import { axisStrokes, dashed, dot, drawAxes, flag, frame, options, settle, stage, str } from "./graph";

export const card: AssetCard = {
  id: "ppf",
  call: "kit.ppf",
  mode: "2d",
  kind: "part",
  domain: "economics",
  summary: "Production possibility frontier: bowed-out curve, inefficient point inside, unattainable outside, growth shift.",
  aliases: ["production possibility frontier", "production possibilities curve", "PPC", "PPF", "opportunity cost", "trade-off", "guns and butter", "scarcity", "economic growth"],
  answers: [
    "what is opportunity cost",
    "why can't a country just make more of everything",
    "what does economic growth look like on a graph",
    "why does making more of one thing cost more and more of another",
  ],
  anchors: [
    { name: "frontier", note: "on the frontier curve, upper part" },
    { name: "efficient", note: "point A on the frontier: all resources used" },
    { name: "efficient2", note: "point B on the frontier, more of the x good than A" },
    { name: "inefficient", note: "the point inside the frontier: idle or wasted resources" },
    { name: "unattainable", note: "the point outside the frontier: not possible with today's resources" },
    { name: "newFrontier", note: "on the shifted-out frontier after growth (the frontier without growth)" },
    { name: "opportunityCost", note: "the drop in the y good to get more of the x good, between A and B" },
    { name: "xIntercept", note: "all resources on the x good" },
    { name: "yIntercept", note: "all resources on the y good" },
    { name: "xAxis", note: "the horizontal axis (the x good)" },
    { name: "yAxis", note: "the vertical axis (the y good)" },
  ],
  params: [
    { name: "x, y", note: "names of the two goods, for the axes", default: "'Consumer goods', 'Capital goods'" },
    { name: "growth", note: "true draws a second frontier shifted outward (more resources or better technology)", default: "false" },
    { name: "cost", note: "true marks the opportunity cost between A and B: the y good given up for more x", default: "true" },
    { name: "points", note: "false hides the inside and outside points and their names", default: "true" },
  ],
  facts: "The frontier is concave (bowed out) because resources are not equally good at making both goods, so opportunity cost rises along it. Points on it are efficient, inside are inefficient (unemployment, idle factories), outside are unattainable. Growth shifts the whole frontier out. The slope at a point is the opportunity cost of one more unit of the x good.",
  example: "const f = kit.ppf({x: 'Pizza', y: 'Robots'}); kit.leader('to get more pizza, give up robots', f + '.opportunityCost')",
};

/** The frontier's reach on each axis (units of each good), before and after growth. */
const [RX, RY] = [8, 8];
const GROW = 1.25;
/** Axis length: room past the frontier for its name, or for the grown frontier. */
const span = (growth: boolean): number => (growth ? 11 : 9.8);

/** The y good the economy can make alongside `x` of the x good, on a frontier scaled by `k`. */
export const frontierY = (x: number, k = 1): number => {
  const u = x / (RX * k);
  return u >= 1 ? 0 : RY * k * Math.sqrt(1 - u * u);
};
/** Whether a point lies inside (-1), on (0) or outside (1) the frontier scaled by `k`. */
export function where([x, y]: Pt, k = 1): -1 | 0 | 1 {
  const v = (x / (RX * k)) ** 2 + (y / (RY * k)) ** 2;
  return Math.abs(v - 1) < 1e-6 ? 0 : v < 1 ? -1 : 1;
}
/** Points A and B on the frontier, the inefficient point inside and the unattainable one outside. */
export const POINTS = {
  a: [4, frontierY(4)] as Pt,
  b: [6, frontierY(6)] as Pt,
  inside: [2.8, 3.4] as Pt,
  outside: [3.6, 8.2] as Pt,
};

const OWN = ["x", "y", "growth", "cost", "points"];

export function ppf(kit: Kit, raw?: unknown): string {
  const o = options(raw, "kit.ppf", OWN, "{x: 'Pizza', y: 'Robots'}");
  const place = o as Place;
  const xGood = str(o.x, "x", "Consumer goods", 22);
  const yGood = str(o.y, "y", "Capital goods", 22);
  const growth = flag(o.growth, "growth", false);
  const cost = flag(o.cost, "cost", true);
  const points = flag(o.points, "points", true);
  const ink = COLORS.ink;

  return kit.add("ppf", [raw], place, 3, (r) => {
    const fsGuess = Math.round(Math.min(26, Math.max(18, Math.min(r.w, r.h) / 20)));
    const right = kit.text(kit.measure, "PPF_2", 0, 0, { size: fsGuess + 2, weight: 700 }).rect.w + 16;
    const f = frame(kit, r, { xMax: span(growth), yMax: span(growth), xName: xGood, yName: yGood, aspect: 1.1, right });
    const { X, Y, fs, box } = f;
    const at = ([x, y]: Pt): Pt => [X(x), Y(y)];
    const arc = (k: number): Pt[] => Array.from({ length: 121 }, (_, i) => {
      const t = (i / 120) * (Math.PI / 2);
      return at([RX * k * Math.sin(t), RY * k * Math.cos(t)]);
    });
    const one = arc(1);
    const two = growth ? arc(GROW) : [];
    const small = Math.max(16, fs - 2);

    // Curve names just past their x-axis ends, raised a little.
    const curveName = (s: string, k: number, color: string): TextBox => {
      const [x, y] = at([RX * k * Math.sin(0.42 * Math.PI), RY * k * Math.cos(0.42 * Math.PI)]);
      return kit.text(kit.measure, s, x + 14, y - fs * 0.3, { size: fs + 2, weight: 700, color, align: "left" });
    };
    const names: TextBox[] = [curveName(growth ? "PPF_1" : "PPF", 1, COLORS.blue)];
    if (growth) names.push(curveName("PPF_2", GROW, COLORS.green));

    const [A, B] = [at(POINTS.a), at(POINTS.b)];
    const letters = [
      kit.text(kit.measure, "A", A[0] + fs * 0.55, A[1] - fs * 0.6, { size: fs, weight: 700 }),
      kit.text(kit.measure, "B", B[0] + fs * 0.75, B[1] + fs * 0.35, { size: fs, weight: 700 }),
    ];
    const inPt = at(POINTS.inside);
    const outPt = at(POINTS.outside);
    const marks: TextBox[] = points ? [
      kit.text(kit.measure, "inefficient", inPt[0], inPt[1] + fs * 1.05, { size: small, weight: 700, color: COLORS.grey }),
      kit.text(kit.measure, "unattainable", outPt[0], outPt[1] - fs * 1.05, { size: small, weight: 700, color: COLORS.red }),
    ] : [];
    settle([...names, ...marks], [...f.names, ...letters]);

    // Opportunity cost: from A, across to B's x, then down to B (the y good given up).
    const corner: Pt = [B[0], A[1]];
    const costTexts: TextBox[] = [];
    if (cost) {
      // The full name where there is room before the graph's right edge, else the short one.
      const say = (s: string): TextBox => kit.text(kit.measure, s, corner[0] + 12, (A[1] + B[1]) / 2, { size: small, weight: 700, color: COLORS.copper, align: "left" });
      const full = say("opportunity cost");
      costTexts.push(full.rect.x + full.rect.w <= box.x + box.w + right - 6 ? full : say("cost"));
    }

    const anchors: Record<string, Pt> = {
      frontier: at([RX * Math.sin(0.12 * Math.PI), RY * Math.cos(0.12 * Math.PI)]),
      efficient: A,
      efficient2: B,
      inefficient: inPt,
      unattainable: outPt,
      newFrontier: growth ? at([RX * GROW * Math.sin(0.18 * Math.PI), RY * GROW * Math.cos(0.18 * Math.PI)]) : at([RX * Math.sin(0.18 * Math.PI), RY * Math.cos(0.18 * Math.PI)]),
      opportunityCost: [B[0], (A[1] + B[1]) / 2],
      xIntercept: at([RX, 0]),
      yIntercept: at([0, RY]),
      xAxis: [X(span(growth) * 0.5), box.y + box.h],
      yAxis: [box.x, Y(span(growth) * 0.5)],
    };
    const texts = [...f.names, ...names, ...letters, ...marks, ...costTexts];
    // Outward arrows between the frontiers, at two spots along them.
    const growthArrows: Pt[][] = growth ? [0.05, 0.34].map((t) => {
      const [s, k] = [Math.sin(t * Math.PI), Math.cos(t * Math.PI)];
      return [at([RX * s * 1.02, RY * k * 1.02]), at([RX * GROW * s * 0.97, RY * GROW * k * 0.97])];
    }) : [];
    // Every line drawn, so notes may sit in the graph's empty space without covering one.
    const strokes: Pt[][] = [...axisStrokes(f), one, ...(growth ? [two, ...growthArrows] : []), ...(cost ? [[A, corner, B]] : [])];

    return {
      bounds: union([box, ...texts.map((t) => t.rect)]), texts, anchors, strokes,
      draw: (c, p) => {
        const axes = stage(p, 0, 0.12);
        drawAxes(c, f, axes);
        for (const t of f.names) drawLabel(c, t, axes);
        // The feasible set, faintly shaded under the frontier.
        const shade = stage(p, 0.4, 0.6);
        if (shade > 0) {
          c.save();
          c.globalAlpha = 0.5 * shade;
          c.beginPath();
          c.moveTo(box.x, box.y + box.h);
          for (const q of one) c.lineTo(...q);
          c.closePath();
          c.fillStyle = tint(COLORS.blue, 0.82);
          c.fill();
          c.restore();
        }
        const curve = stage(p, 0.1, 0.45);
        line(c, partial(one, curve), COLORS.blue, 4);
        drawLabel(c, names[0], curve);
        if (growth) {
          const g = stage(p, 0.75, 0.95);
          c.save();
          c.setLineDash([12, 8]);
          line(c, partial(two, g), COLORS.green, 4);
          c.restore();
          if (g > 0) {
            // Outward arrows show the shift.
            for (const a of growthArrows) arrowLine(c, partial(a, g), COLORS.green, 3, 11);
          }
          drawLabel(c, names[1], g);
        }
        const pts = stage(p, 0.45, 0.65);
        if (cost && pts > 0) {
          c.save();
          c.globalAlpha = pts;
          dashed(c, [A, corner], COLORS.grey);
          c.restore();
          arrowLine(c, partial([corner, [B[0], B[1] - 9]], pts), COLORS.copper, 3.5, 12);
          for (const t of costTexts) drawLabel(c, t, pts);
        }
        if (pts > 0) {
          dot(c, A, ink, 7 * pts);
          dot(c, B, ink, 7 * pts);
          for (const t of letters) drawLabel(c, t, pts);
        }
        if (points) {
          const k = stage(p, 0.6, 0.78);
          if (k > 0) {
            dot(c, inPt, COLORS.grey, 7 * k);
            dot(c, outPt, COLORS.red, 7 * k, true);
            for (const t of marks) drawLabel(c, t, k);
          }
        }
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: ppf,
  gallery: [
    "kit.ppf({growth: true, x: 'Food', y: 'Machines'})",
    "kit.ppf({cost: false, points: false})",
    "kit.ppf({slot: 'left', x: 'Butter', y: 'Guns'})",
    "const f = kit.ppf({x: 'Pizza', y: 'Robots'}); kit.title('What a country can make'); kit.leader('idle workers', f + '.inefficient'); kit.leader('out of reach today', f + '.unattainable'); kit.leader('every point on it is efficient', f + '.frontier')",
  ],
};
