// A client-server sequence diagram: named lifelines across the top, messages as arrows in time order down
// the page, replies dashed, self-calls as loops, and activation bars while a lifeline is busy answering.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Pt, type Rect, type TextBox, COLORS, PAPER, drawLabel, paint, clamp01, tint } from "../../../kit";
import {
  anchorKey, arrowPath, solid, dashed, fitLines, isObj, lookup, onlyKeys, options, place, rectPts, roundBox, text,
} from "./common";

export const card: AssetCard = {
  id: "sequence",
  call: "kit.sequence",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A sequence diagram: lifelines (Browser, DNS, Server...) and the messages between them in time order, replies dashed.",
  aliases: ["sequence diagram", "client server diagram", "request response", "message flow", "handshake", "tcp handshake", "http request", "login flow", "protocol exchange", "uml sequence"],
  answers: [
    "what happens when I type a URL into my browser",
    "how does the TCP three-way handshake work",
    "what happens when I log in to a website",
    "how does a web page get from the server to me",
  ],
  anchors: [
    { name: "actor1", note: "the lifelines' name boxes by number, left to right; each also answers to its name ('Browser', 'DNS')" },
    { name: "actor2", note: "the second lifeline" },
    { name: "msg1", note: "the middle of each message arrow, by number in time order" },
    { name: "msg2", note: "the second message" },
  ],
  params: [
    { name: "actors", note: "2 to 6 lifeline names, left to right; left out, they come from the messages in order" },
    { name: "messages", note: "1 to 16, in order: 'Browser -> DNS: where is example.com?' ('-->' for a reply), or {from, to, label, reply: true}; from = to is a self-call" },
    { name: "activations", note: "false hides the bars that show a lifeline busy between a request and its reply", default: "true" },
    { name: "numbered", note: "true puts 1, 2, 3 before the labels", default: "false" },
  ],
  facts: "Time runs down the page. Solid arrows are requests or calls; dashed arrows are replies. A bar on a lifeline runs from the request it receives to the reply it sends.",
  example: "const s = kit.sequence({messages: ['Browser -> DNS: where is example.com?', 'DNS --> Browser: 93.184.215.14', 'Browser -> Server: GET /index.html', 'Server --> Browser: 200 OK + page']}); kit.leader('the address book of the internet', s + '.DNS')",
};

interface Msg { from: number; to: number; label: string; reply: boolean }
const USAGE = "kit.sequence({messages: ['Browser -> Server: GET /', 'Server --> Browser: 200 OK']})";
const ARROW = /^\s*(.+?)\s*(-->>|->>|-->|->|=>|→)\s*(.+?)\s*(?::\s*(.*))?$/;

function readMessages(v: unknown, actors: string[] | null): { actors: string[]; msgs: Msg[] } {
  if (!Array.isArray(v) || v.length === 0) throw new Error(`messages must be a list in time order: ${USAGE}`);
  if (v.length > 16) throw new Error("at most 16 messages fit: split the story into two diagrams");
  const raw = v.map((m) => {
    let from: unknown;
    let to: unknown;
    let label: unknown;
    let reply: boolean | undefined;
    if (typeof m === "string") {
      const hit = ARROW.exec(m);
      if (!hit) throw new Error(`"${m}" is not a message: write 'Browser -> Server: GET /' (or '-->' for a reply)`);
      [from, to, label] = [hit[1], hit[3], hit[4] ?? ""];
      reply = hit[2].startsWith("--");
    } else if (Array.isArray(m)) {
      [from, to, label] = m;
      if (typeof m[3] === "boolean") reply = m[3];
    } else if (isObj(m)) {
      from = m.from ?? m.source ?? m.sender;
      to = m.to ?? m.target ?? m.receiver;
      label = m.label ?? m.text ?? m.message ?? m.msg ?? m.name ?? "";
      const r = m.reply ?? m.dashed ?? m.return ?? m.response;
      if (typeof r === "boolean") reply = r;
    }
    const [f, t] = [text(from), text(to)];
    if (f === undefined || t === undefined) throw new Error(`each message names who sends it and who gets it: 'Browser -> Server: GET /' or {from: 'Browser', to: 'Server', label: 'GET /'}`);
    return { f, t, label: text(label) ?? "", reply: reply ?? false };
  });
  let list = actors;
  if (!list) {
    list = [];
    for (const m of raw) for (const n of [m.f, m.t]) if (!list.some((a) => a.toLowerCase() === n.toLowerCase())) list.push(n);
  }
  const names = list;
  const msgs = raw.map((m) => ({ from: names.indexOf(lookup(m.f, names, "actor")), to: names.indexOf(lookup(m.t, names, "actor")), label: m.label, reply: m.reply }));
  return { actors: names, msgs };
}

interface Bar { actor: number; from: number; to: number; level: number }

/** Activation bars: a request opens one on its receiver, the receiver's next reply closes it; a self-call nests one. */
export function activations(n: number, msgs: Msg[]): Bar[] {
  const open: { start: number; level: number }[][] = Array.from({ length: n }, () => []);
  const bars: Bar[] = [];
  msgs.forEach((m, i) => {
    if (m.from === m.to) {
      bars.push({ actor: m.from, from: i, to: i + 0.6, level: open[m.from].length + 1 });
      return;
    }
    if (m.reply) {
      const top = open[m.from].pop();
      if (top) bars.push({ actor: m.from, from: top.start, to: i, level: top.level });
    } else {
      open[m.to].push({ start: i, level: open[m.to].length + 1 });
    }
  });
  open.forEach((stack, actor) => {
    for (const o of stack) bars.push({ actor, from: o.start, to: msgs.length - 0.5, level: o.level });
  });
  return bars;
}

/** Where a message label goes along its arrow from x1 to x2 (`between`: the lifelines it passes over): centred
 *  in the clear gap next to the sender when `w` fits there, else centred on the arrow with a paper backing that
 *  interrupts the lifelines under it, as UML tools draw it. */
export function labelSpot(x1: number, x2: number, between: number[], w: number, pad = 10): { cx: number; backed: boolean } {
  if (between.length === 0) return { cx: (x1 + x2) / 2, backed: false };
  const near = x2 > x1 ? Math.min(...between) : Math.max(...between);
  if (w <= Math.abs(near - x1) - 2 * pad) return { cx: (x1 + near) / 2, backed: false };
  return { cx: (x1 + x2) / 2, backed: true };
}

export function sequence(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  const a = options(o, more, USAGE);
  onlyKeys(a, ["actors", "messages", "activations", "numbered", "lifelines", "participants"], "sequence");
  const given = a.actors ?? a.lifelines ?? a.participants;
  let actors: string[] | null = null;
  if (given !== undefined) {
    if (!Array.isArray(given)) throw new Error("actors is a list of lifeline names: actors: ['Browser', 'Server']");
    actors = given.map((x) => {
      const s = text(x) ?? (isObj(x) ? text(x.name ?? x.label) : undefined);
      if (s === undefined) throw new Error("each actor is a short name like 'Browser'");
      return s;
    });
  }
  if (a.messages === undefined) throw new Error(`sequence needs messages: ${USAGE}`);
  const read = readMessages(a.messages, actors);
  const names = read.actors;
  const msgs = read.msgs;
  if (names.length < 2) throw new Error("a sequence needs at least 2 lifelines, like a Browser and a Server");
  if (names.length > 6) throw new Error("at most 6 lifelines fit: leave out the least important");
  const bars = a.activations === false ? [] : activations(names.length, msgs);
  const numbered = a.numbered === true;
  const accent = paint(typeof a.color === "string" ? a.color : undefined, "teal");

  return kit.add("sequence", [a], place(a), 0.8 + Math.min(3.2, msgs.length * 0.3), (r) => {
    const n = names.length;
    const colW = Math.min(r.w / n, n <= 2 ? 330 : n === 3 ? 280 : 250);
    const x0 = r.x + (r.w - colW * n) / 2;
    const xs = names.map((_, i) => x0 + (i + 0.5) * colW);
    // Header boxes.
    const headSize = Math.max(18, Math.min(26, colW * 0.13));
    const headH = headSize * 2.1;
    // Rows: a self-call takes a little more room for its loop. The whole diagram is centred in its place.
    const weights = msgs.map((m) => (m.from === m.to ? 1.5 : 1));
    const total = weights.reduce((s, w) => s + w, 0);
    // Rows spread to fill a tall board, up to a spacing that still reads as one exchange.
    const rowH = Math.min(120, (r.h - headH - 28) / total);
    if (rowH < 30) throw new Error(`${msgs.length} messages do not fit this slot: use the full slot or fewer messages`);
    const y0 = r.y + (r.h - (headH + 28 + rowH * total)) / 2;
    const heads = names.map((nm, i) => {
      const texts = fitLines(kit, nm, xs[i], y0 + headH / 2, colW - 34, headH - 8, { size: headSize, weight: 700, maxLines: 2, on: tint(accent, 0.84) });
      const w = Math.min(colW - 12, Math.max(...texts.map((t) => t.rect.w)) + 30);
      return { box: { x: xs[i] - w / 2, y: y0, w, h: headH } as Rect, texts };
    });
    const top = y0 + headH + 14;
    const base = Math.max(16, Math.min(24, rowH * 0.42));
    // One size for every label: the largest at which each fits on one line, but never below 18 for that.
    const room = (m: Msg): number => (m.from === m.to ? colW * 0.7 : Math.abs(xs[m.to] - xs[m.from]) - 36);
    const best = (m: Msg, i: number): number => {
      const label = (numbered ? `${i + 1}. ` : "") + m.label;
      for (let k = base; k > 18; k -= 1) if (kit.text(kit.measure, label, 0, 0, { size: k, weight: 600 }).rect.w <= room(m)) return k;
      return Math.min(base, 18);
    };
    const size = Math.min(base, ...msgs.map((m, i) => (m.label && m.from !== m.to ? best(m, i) : base)));
    const lines = rowH >= size * 2.4 + 18 ? 2 : 1;
    const ys: number[] = [];
    let y = top;
    for (const w of weights) { ys.push(w > 1 ? y + rowH * 0.42 : y + rowH * 0.78); y += rowH * w; }
    const bottom = y + 6;
    const loopH = rowH * 0.6;
    // Bars as rectangles: from the request in to the reply out; a self-call's bar spans its loop.
    const barW = 14;
    const barRects = bars.map((b) => {
      const self = msgs[b.from]?.from === msgs[b.from]?.to && b.to === b.from + 0.6;
      const y0 = ys[b.from] + (self ? 3 : -4);
      const y1 = self ? ys[b.from] + loopH + 6 : Number.isInteger(b.to) ? ys[b.to] + 4 : bottom - 4;
      return { b, rect: { x: xs[b.actor] - barW / 2 + (b.level - 1) * 6, y: y0, w: barW, h: Math.max(10, y1 - y0) } as Rect };
    });
    const edgeX = (actor: number, i: number, toward: number): number => {
      const live = barRects.filter((br) => br.b.actor === actor && br.rect.y <= ys[i] + 1 && br.rect.y + br.rect.h >= ys[i] - 1);
      if (live.length === 0) return xs[actor];
      const right = Math.max(...live.map((br) => br.rect.x + br.rect.w));
      const left = Math.min(...live.map((br) => br.rect.x));
      return toward > xs[actor] ? right : left;
    };
    const texts: TextBox[] = heads.flatMap((h) => h.texts);
    const arrows = msgs.map((m, i) => {
      const yy = ys[i];
      const label = (numbered ? `${i + 1}. ` : "") + m.label;
      if (m.from === m.to) {
        const x = edgeX(m.from, i, xs[m.from] + 1);
        const w = Math.min(46, colW * 0.22);
        const h = loopH;
        const own = barRects.find((br) => br.b.from === i && br.b.actor === m.from);
        const back = own ? own.rect.x + own.rect.w : x + 2;
        const pts: Pt[] = [[x, yy], [Math.max(x, back) + w, yy], [Math.max(x, back) + w, yy + h], [back, yy + h]];
        const room = (m.from === n - 1 ? r.x + r.w - (x + w) : colW - (x + w - xs[m.from]) - 10) - 12;
        const ts = label ? fitLines(kit, label, Math.max(x, back) + w + 10, yy + h / 2, Math.max(60, room), rowH * 1.2, { size, weight: 600, maxLines: lines, align: "left" }) : [];
        return { pts, texts: ts, mid: [Math.max(x, back) + w, yy + h / 2] as Pt, reply: m.reply, backed: false };
      }
      const toward = xs[m.to];
      const x1 = edgeX(m.from, i, toward);
      const x2 = edgeX(m.to, i, xs[m.from]);
      const pts: Pt[] = [[x1, yy], [x2, yy]];
      const span = Math.abs(x2 - x1);
      const ts = label ? fitLines(kit, label, (x1 + x2) / 2, 0, span - 18, rowH * 0.72, { size, weight: 600, maxLines: lines }) : [];
      // Sit the label just above its arrow.
      // Off any lifeline it passes over: in the clear gap beside the sender, else on a paper backing.
      let backed = false;
      let mid: Pt = [(x1 + x2) / 2, yy];
      if (ts.length) {
        const bottomOf = Math.max(...ts.map((t) => t.rect.y + t.rect.h));
        const between = xs.filter((_, k) => k !== m.from && k !== m.to && (xs[k] - xs[m.from]) * (xs[k] - xs[m.to]) < 0);
        const spot = labelSpot(x1, x2, between, Math.max(...ts.map((t) => t.rect.w)));
        backed = spot.backed;
        mid = [spot.cx, yy];
        for (const t of ts) { t.rect.y += yy - 5 - bottomOf; t.rect.x += spot.cx - (x1 + x2) / 2; }
      }
      return { pts, texts: ts, mid, reply: m.reply, backed };
    });
    texts.push(...arrows.flatMap((ar) => ar.texts));
    const anchors: Record<string, Pt> = {};
    heads.forEach((h, i) => {
      const at: Pt = [xs[i], h.box.y + h.box.h / 2];
      anchors[`actor${i + 1}`] = at;
    });
    heads.forEach((h, i) => {
      const key = anchorKey(names[i]);
      if (!(key in anchors)) anchors[key] = [xs[i], h.box.y + h.box.h / 2];
    });
    arrows.forEach((ar, i) => { anchors[`msg${i + 1}`] = ar.mid; });
    const pts = heads.flatMap((h) => rectPts(h.box)).concat(texts.flatMap((t) => rectPts(t.rect)), [[xs[0], bottom], [xs[n - 1], bottom]]);
    const strokes: Pt[][] = [
      ...heads.flatMap((h) => solid(h.box)), ...xs.map((x, i): Pt[] => [[x, heads[i].box.y + heads[i].box.h], [x, bottom]]),
      ...arrows.map((ar) => ar.pts), ...barRects.flatMap((br) => solid(br.rect)),
    ];
    const xsAll = pts.map((p) => p[0]);
    const ysAll = pts.map((p) => p[1]);
    const bounds: Rect = { x: Math.min(...xsAll), y: Math.min(...ysAll), w: Math.max(...xsAll) - Math.min(...xsAll), h: Math.max(...ysAll) - Math.min(...ysAll) };
    const fill = tint(accent, 0.84);
    const when = (i: number): number => 0.15 + (i / msgs.length) * 0.85;
    const step = 0.85 / msgs.length;
    return {
      bounds, texts, strokes, anchors,
      draw: (c, p) => {
        const k0 = clamp01(p / 0.15);
        for (let i = 0; i < n; i++) {
          const h = heads[i];
          c.globalAlpha = k0;
          dashed(c, [[xs[i], h.box.y + h.box.h], [xs[i], h.box.y + h.box.h + (bottom - h.box.y - h.box.h) * k0]], COLORS.grey, 2, [7, 7]);
          roundBox(c, h.box, 10, fill, accent, 2.5);
          for (const t of h.texts) drawLabel(c, t, k0);
          c.globalAlpha = 1;
        }
        for (const br of barRects) {
          const k = clamp01((p - when(br.b.from)) / step);
          if (k <= 0) continue;
          c.globalAlpha = k;
          c.fillStyle = tint(accent, 0.6);
          c.strokeStyle = COLORS.ink;
          c.lineWidth = 2;
          c.fillRect(br.rect.x, br.rect.y, br.rect.w, br.rect.h);
          c.strokeRect(br.rect.x, br.rect.y, br.rect.w, br.rect.h);
          c.globalAlpha = 1;
        }
        arrows.forEach((ar, i) => {
          const k = clamp01((p - when(i)) / step);
          if (k <= 0) return;
          arrowPath(c, ar.pts, k, ar.reply ? COLORS.grey : COLORS.ink, 2.5, { dash: ar.reply, open: ar.reply, size: 13 });
          if (ar.backed) {
            c.globalAlpha = k;
            c.fillStyle = PAPER;
            for (const t of ar.texts) c.fillRect(t.rect.x - 4, t.rect.y, t.rect.w + 8, t.rect.h);
            c.globalAlpha = 1;
          }
          for (const t of ar.texts) drawLabel(c, t, k);
        });
      },
    };
  }, "full");
}

export const asset: Asset2d = {
  card,
  build: sequence,
  gallery: [
    "kit.title('The TCP three-way handshake'); kit.sequence({actors: ['Client', 'Server'], messages: ['Client -> Server: SYN (seq = x)', 'Server -> Client: SYN-ACK (seq = y, ack = x+1)', 'Client -> Server: ACK (ack = y+1)'], activations: false, numbered: true, slot: 'left-half'}); kit.label('Both sides send data', {slot: 'right-half'})",
    "kit.sequence({messages: ['User -> Browser: types example.com', 'Browser -> Browser: check cache', 'Browser -> DNS: where is example.com?', 'DNS --> Browser: 93.184.215.14', 'Browser -> Server: open TCP connection', 'Server --> Browser: connected', 'Browser -> Server: GET / over HTTPS', 'Server -> Database: fetch page data', 'Database --> Server: rows', 'Server --> Browser: 200 OK + HTML', 'Browser --> User: shows the page'], numbered: true})",
    "const s = kit.sequence({actors: ['You', 'Website', 'Database'], messages: [{from: 'You', to: 'Website', label: 'username + password'}, {from: 'Website', to: 'Database', label: 'look up the password hash'}, {from: 'Database', to: 'Website', label: 'hash', reply: true}, {from: 'Website', to: 'Website', label: 'hash the password and compare'}, {from: 'Website', to: 'You', label: 'session cookie', reply: true}], slot: 'full', at: [0.4, 0.5], span: [0.8, 1]}); kit.leader('never stored as plain text', s + '.msg4', {side: 'right'}); kit.leader('proves who you are next time', s + '.msg5', {side: 'right'})",
    "kit.sequence({actors: ['Phone', 'Wi-Fi', 'Router', 'Server'], messages: ['Phone -> Server: one request carried through every hop on its way', 'Server --> Phone: the reply'], activations: false})",
  ],
};
