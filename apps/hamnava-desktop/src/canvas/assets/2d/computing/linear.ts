// The stack (last in, first out) and the queue (first in, first out), drawn the way textbooks do: a stack as
// boxes in an open-topped bin with "top" marked, a queue as boxes in an open pipe with "front" and "rear", and
// the named operation shown by the item sliding in or out along an arrow.
import { type Kit, type Pt, type Rect, type TextBox, COLORS, drawLabel, paint, clamp01, ease, tint } from "../../../kit";
import { arrowPath, choice, convexHull, isObj, onlyKeys, options, place, rectPts, roundBox, text } from "./common";

export type LinearKind = "stack" | "queue";
type Op = "none" | "push" | "pop" | "peek";

const OPS: Record<LinearKind, Record<string, Op>> = {
  stack: { none: "none", push: "push", pop: "pop", peek: "peek", top: "peek" },
  queue: {
    none: "none", enqueue: "push", add: "push", offer: "push", push: "push", insert: "push",
    dequeue: "pop", remove: "pop", poll: "pop", pop: "pop", peek: "peek", front: "peek",
  },
};
const MAX: Record<LinearKind, number> = { stack: 8, queue: 7 };
const USAGE: Record<LinearKind, string> = {
  stack: "kit.dataStack({items: ['a', 'b', 'c'], op: 'push', value: 'd'})",
  queue: "kit.queue({items: ['Ann', 'Ben', 'Cal'], op: 'enqueue', value: 'Dee'})",
};

/** The items after the operation and which one moved, for tests and anchors. */
export function apply(kind: LinearKind, items: string[], op: Op, value: string): { after: string[]; moved: string | null } {
  if (op === "push") return { after: [...items, value], moved: value };
  if (op === "pop") {
    if (kind === "stack") return { after: items.slice(0, -1), moved: items[items.length - 1] ?? null };
    return { after: items.slice(1), moved: items[0] ?? null };
  }
  return { after: items, moved: null };
}

export function linear(kind: LinearKind, kit: Kit, o: unknown, more: unknown): string {
  const call = kind === "stack" ? "dataStack" : "queue";
  const a = options(Array.isArray(o) ? { items: o } : o, more, USAGE[kind]);
  onlyKeys(a, ["items", "op", "value", "operation"], call);
  if (a.items === undefined) throw new Error(`${call} needs items (${kind === "stack" ? "bottom first, the last is the top" : "front first"}): ${USAGE[kind]}`);
  if (!Array.isArray(a.items)) throw new Error(`items must be a list: ${USAGE[kind]}`);
  if (a.items.length > MAX[kind]) throw new Error(`at most ${MAX[kind]} items fit a ${kind}: show fewer`);
  const items = a.items.map((v) => {
    const s = text(v) ?? (isObj(v) ? text(v.name ?? v.label ?? v.value) : undefined);
    if (s === undefined) throw new Error("each item is a short word or number, like 'a' or 42");
    return s;
  });
  const opName = String(a.op ?? a.operation ?? "none").replace(/\(.*\)$/, "").trim().toLowerCase();
  const op = OPS[kind][opName] ?? OPS[kind][choice(opName, Object.keys(OPS[kind]), "none", "op")];
  const value = text(a.value) ?? (op === "push" ? "new" : "");
  if (op === "push" && items.length >= MAX[kind]) throw new Error(`a ${kind} of ${items.length} has no room drawn for one more: start with at most ${MAX[kind] - 1} items`);
  if ((op === "pop" || op === "peek") && items.length === 0) {
    throw new Error(`the ${kind} is empty, so there is nothing to ${opName} (that is an underflow): give it some items first`);
  }
  const accent = paint(typeof a.color === "string" ? a.color : undefined, "copper");
  const { after, moved } = apply(kind, items, op, value);
  const opText = kind === "stack"
    ? { push: `push(${value})`, pop: `pop() → ${moved ?? ""}`, peek: `peek() → ${items[items.length - 1] ?? ""}`, none: "" }[op]
    : { push: `enqueue(${value})`, pop: `dequeue() → ${moved ?? ""}`, peek: `peek() → ${items[0] ?? ""}`, none: "" }[op];
  return kit.add(call, [a], place(a), op === "none" ? 0.8 : 2.2, (r) => (kind === "stack"
    ? stackBuilt(kit, r, items, op, value, after, opText, accent)
    : queueBuilt(kit, r, items, op, value, after, opText, accent)), "full");
}

const fill = tint(COLORS.teal, 0.8);
const sizeFor = (kit: Kit, list: string[], w: number, start: number): number => {
  for (let k = start; k > 16; k -= 1) if (list.every((s) => kit.text(kit.measure, s, 0, 0, { size: k, weight: 700 }).rect.w <= w)) return k;
  return 16;
};

function stackBuilt(kit: Kit, r: Rect, items: string[], op: Op, value: string, after: string[], opText: string, accent: string) {
  const all = op === "push" ? [...items, value] : items;
  const slots = Math.max(all.length, 1);
  // Room above the bin for the item going in or out, and its label.
  const h = Math.max(32, Math.min(64, (r.h - 30) / (slots + (op === "push" || op === "pop" ? 1.7 : 0.6))));
  const longest = Math.max(...all.map((s) => kit.text(kit.measure, s, 0, 0, { size: 28, weight: 700 }).rect.w), 60);
  const w = Math.max(130, Math.min(r.w * 0.42, 300, longest + 48));
  const size = sizeFor(kit, all, w - 24, Math.min(28, h * 0.5));
  const cx = r.x + r.w / 2;
  // The bin and the room above it, centred in the place.
  const used = (slots + (op === "push" || op === "pop" ? 1 : 0)) * h + 34;
  const binBottom = Math.min(r.y + r.h - 8, r.y + (r.h + used) / 2);
  const binTop = binBottom - slots * h - 12;
  const boxAt = (i: number): Rect => ({ x: cx - w / 2, y: binBottom - 6 - (i + 1) * h + 3, w, h: h - 6 });
  const outside: Rect = { x: cx - w / 2, y: binTop - h - 14, w, h: h - 6 };
  const texts: TextBox[] = [];
  const label = (s: string, b: Rect): TextBox => kit.text(kit.measure, s, b.x + b.w / 2, b.y + b.h / 2, { size, weight: 700, max: b.w - 16, on: fill });
  const boxes = all.map((s, i) => {
    const moving = (op === "push" && i === all.length - 1) || (op === "pop" && i === items.length - 1);
    const end = moving && op === "pop" ? outside : boxAt(i);
    const start = moving && op === "push" ? outside : boxAt(i);
    const t = label(s, end);
    texts.push(t);
    return { s, i, start, end, t, moving };
  });
  const topIndex = after.length - 1;
  const topBox = topIndex >= 0 ? boxAt(topIndex) : null;
  // "top" marker on the left, pointing at the top item.
  const marker = topBox ? kit.text(kit.measure, "top", topBox.x - 58, topBox.y + topBox.h / 2, { size: 24, weight: 700, color: COLORS.ink, align: "right" }) : null;
  if (marker) texts.push(marker);
  // The operation arrow on the right, from outside the bin to the slot (push) or back out (pop).
  const ax = cx + w / 2 + 30;
  const slotY = boxAt(op === "push" ? all.length - 1 : Math.max(0, items.length - 1));
  const arrow: Pt[] = op === "push" ? [[ax, outside.y + outside.h / 2], [ax, slotY.y + slotY.h / 2]]
    : op === "pop" ? [[ax, slotY.y + slotY.h / 2], [ax, outside.y + outside.h / 2]]
      : op === "peek" && topBox ? [[ax + 40, topBox.y + topBox.h / 2], [cx + w / 2 + 8, topBox.y + topBox.h / 2]] : [];
  let opBox = opText ? kit.text(kit.measure, opText, ax + (op === "peek" ? 52 : 14), arrow.length ? (arrow[0][1] + arrow[1][1]) / 2 : 0, { size: 26, weight: 700, color: accent, align: "left", max: Math.max(80, r.x + r.w - ax - 20) }) : null;
  // No room beside the arrow: the operation goes above the item moving in or out.
  if (opBox && opBox.tooLong) opBox = kit.text(kit.measure, opText, cx, outside.y - 22, { size: 26, weight: 700, color: accent, max: r.w });
  if (opBox) texts.push(opBox);
  const bin: Pt[] = [[cx - w / 2 - 10, binTop], [cx - w / 2 - 10, binBottom], [cx + w / 2 + 10, binBottom], [cx + w / 2 + 10, binTop]];
  const anchors: Record<string, Pt> = {};
  // Items are pinned inside their right end, clear of their names.
  const pin = (b: Rect): Pt => [b.x + b.w - 12, b.y + b.h / 2];
  all.forEach((_, i) => { anchors[`item${i + 1}`] = pin(boxes[i].end); });
  if (topBox) anchors.top = pin(topBox);
  anchors.bottom = [cx, binBottom - 4];
  const movedBox = boxes.find((b) => b.moving);
  if (movedBox) anchors.new = pin(movedBox.end);
  if (arrow.length) anchors.op = [(arrow[0][0] + arrow[1][0]) / 2, (arrow[0][1] + arrow[1][1]) / 2];
  return finish(texts, [...bin, ...boxes.flatMap((b) => [...rectPts(b.start), ...rectPts(b.end)]), ...arrow], anchors, (c, p) => {
    const base = clamp01(p / 0.4);
    const move = op === "none" ? 1 : ease(clamp01((p - 0.45) / 0.45));
    c.globalAlpha = base;
    c.strokeStyle = COLORS.ink;
    c.lineWidth = 4;
    c.lineJoin = c.lineCap = "round";
    c.beginPath();
    bin.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
    c.stroke();
    c.globalAlpha = 1;
    for (const b of boxes) drawItem(c, b, base, move, accent, op === "peek" && b.i === items.length - 1 && p > 0.5);
    if (marker && topBox) {
      const k = op === "none" ? base : clamp01((p - 0.85) / 0.15);
      arrowPath(c, [[topBox.x - 52, topBox.y + topBox.h / 2], [topBox.x - 12, topBox.y + topBox.h / 2]], k, COLORS.ink, 3, { size: 12 });
      drawLabel(c, marker, k);
    }
    if (arrow.length) arrowPath(c, arrow, clamp01((p - 0.4) / 0.4), accent, 4, { size: 16 });
    if (opBox) drawLabel(c, opBox, clamp01((p - 0.4) / 0.2));
  });
}

function queueBuilt(kit: Kit, r: Rect, items: string[], op: Op, value: string, after: string[], opText: string, accent: string) {
  const all = op === "push" ? [...items, value] : items;
  const n = Math.max(all.length, 1);
  const longest = Math.max(...all.map((s) => kit.text(kit.measure, s, 0, 0, { size: 28, weight: 700 }).rect.w), 50);
  // Slots for every item, plus room at each end for the one coming in (right) or leaving (left).
  const w = Math.max(70, Math.min(180, longest + 36, (r.w - 40) / (n + 2.4)));
  const h = Math.max(44, Math.min(86, r.h * 0.26, w * 0.9));
  const size = sizeFor(kit, all, w - 18, Math.min(28, h * 0.42));
  const rowW = n * w;
  const x0 = r.x + (r.w - rowW) / 2;
  const cy = r.y + r.h * 0.5 + 10;
  const boxAt = (i: number): Rect => ({ x: x0 + i * w + 3, y: cy - h / 2 + 3, w: w - 6, h: h - 6 });
  const outLeft: Rect = { ...boxAt(0), x: x0 - w * 1.2 + 3 };
  const outRight: Rect = { ...boxAt(n - 1), x: x0 + n * w + w * 0.2 + 3 };
  const texts: TextBox[] = [];
  const boxes = all.map((s, i) => {
    const moving = (op === "push" && i === all.length - 1) || (op === "pop" && i === 0);
    const end = moving && op === "pop" ? outLeft : boxAt(i);
    const start = moving && op === "push" ? outRight : boxAt(i);
    const t = kit.text(kit.measure, s, end.x + end.w / 2, end.y + end.h / 2, { size, weight: 700, max: end.w - 12, on: fill });
    texts.push(t);
    return { s, i, start, end, t, moving };
  });
  // front and rear under the row, after the operation.
  const firstAfter = op === "pop" ? 1 : 0;
  const lastAfter = all.length - 1;
  const marks: { t: TextBox; at: Rect }[] = [];
  if (after.length > 0) {
    const front = boxAt(firstAfter);
    const rear = boxAt(lastAfter);
    const below = cy + h / 2 + 30;
    if (firstAfter === lastAfter) {
      marks.push({ t: kit.text(kit.measure, "front = rear", front.x + front.w / 2, below, { size: 22, weight: 700 }), at: front });
    } else {
      marks.push({ t: kit.text(kit.measure, "front", front.x + front.w / 2, below, { size: 22, weight: 700 }), at: front });
      marks.push({ t: kit.text(kit.measure, "rear", rear.x + rear.w / 2, below, { size: 22, weight: 700 }), at: rear });
    }
  }
  texts.push(...marks.map((m) => m.t));
  const above = cy - h / 2 - 26;
  const arrow: Pt[] = op === "push" ? [[outRight.x + outRight.w, above], [boxAt(n - 1).x + 8, above]]
    : op === "pop" ? [[boxAt(0).x + boxAt(0).w - 8, above], [outLeft.x, above]]
      : op === "peek" ? [[boxAt(0).x + boxAt(0).w / 2, above - 30], [boxAt(0).x + boxAt(0).w / 2, cy - h / 2 - 4]] : [];
  let opBox: TextBox | null = null;
  if (opText && arrow.length) {
    const midX = op === "peek" ? arrow[0][0] : (arrow[0][0] + arrow[1][0]) / 2;
    const y = Math.min(arrow[0][1], arrow[1][1]) - 24;
    opBox = kit.text(kit.measure, opText, midX, y, { size: 26, weight: 700, color: accent, max: r.w * 0.6 });
    // Keep it on the board.
    const over = opBox.rect.x + opBox.rect.w - (r.x + r.w);
    if (over > 0) opBox.rect.x -= over;
    if (opBox.rect.x < r.x) opBox.rect.x = r.x;
    texts.push(opBox);
  }
  const pipeL = x0 - 8;
  const pipeR = x0 + rowW + 8;
  const pipe: Pt[][] = [[[pipeL, cy - h / 2 - 6], [pipeR, cy - h / 2 - 6]], [[pipeL, cy + h / 2 + 6], [pipeR, cy + h / 2 + 6]]];
  const anchors: Record<string, Pt> = {};
  // Items are pinned inside their top edge, clear of their names.
  const pin = (b: Rect): Pt => [b.x + b.w / 2, b.y + 8];
  all.forEach((_, i) => { anchors[`item${i + 1}`] = pin(boxes[i].end); });
  if (after.length > 0) { anchors.front = pin(boxAt(firstAfter)); anchors.rear = pin(boxAt(lastAfter)); }
  const movedBox = boxes.find((b) => b.moving);
  if (movedBox) anchors.new = pin(movedBox.end);
  if (arrow.length) anchors.op = [(arrow[0][0] + arrow[1][0]) / 2, (arrow[0][1] + arrow[1][1]) / 2];
  return finish(texts, [...pipe.flat(), ...boxes.flatMap((b) => [...rectPts(b.start), ...rectPts(b.end)]), ...arrow], anchors, (c, p) => {
    const base = clamp01(p / 0.4);
    const move = op === "none" ? 1 : ease(clamp01((p - 0.45) / 0.45));
    for (const seg of pipe) {
      c.globalAlpha = base;
      c.strokeStyle = COLORS.ink;
      c.lineWidth = 4;
      c.lineCap = "round";
      c.beginPath();
      c.moveTo(...seg[0]);
      c.lineTo(...seg[1]);
      c.stroke();
    }
    c.globalAlpha = 1;
    for (const b of boxes) drawItem(c, b, base, move, accent, op === "peek" && b.i === 0 && p > 0.5);
    const k = op === "none" ? base : clamp01((p - 0.85) / 0.15);
    for (const m of marks) drawLabel(c, m.t, k);
    if (arrow.length) arrowPath(c, arrow, clamp01((p - 0.4) / 0.4), accent, 4, { size: 16 });
    if (opBox) drawLabel(c, opBox, clamp01((p - 0.4) / 0.2));
  });
}


function drawItem(c: CanvasRenderingContext2D, b: { start: Rect; end: Rect; t: TextBox; moving: boolean }, base: number, move: number, accent: string, lit: boolean): void {
  const k = b.moving ? move : 1;
  const x = b.start.x + (b.end.x - b.start.x) * k;
  const y = b.start.y + (b.end.y - b.start.y) * k;
  const alpha = b.moving ? Math.min(base, clamp01(move * 3)) : base;
  if (alpha <= 0) return;
  c.globalAlpha = alpha;
  const hot = b.moving || lit;
  roundBox(c, { x, y, w: b.end.w, h: b.end.h }, 8, hot ? tint(accent, 0.72) : fill, hot ? accent : COLORS.teal, hot ? 3.5 : 2.5);
  c.globalAlpha = 1;
  // The name rides with its box.
  drawLabel(c, { ...b.t, rect: { ...b.t.rect, x: b.t.rect.x + x - b.end.x, y: b.t.rect.y + y - b.end.y } }, alpha);
}

function finish(texts: TextBox[], pts: Pt[], anchors: Record<string, Pt>, draw: (c: CanvasRenderingContext2D, p: number) => void) {
  const all = [...pts, ...texts.flatMap((t) => rectPts(t.rect))];
  const xs = all.map((q) => q[0]);
  const ys = all.map((q) => q[1]);
  return {
    bounds: { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) },
    texts, hull: convexHull(all), anchors, draw,
  };
}
