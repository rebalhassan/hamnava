// A packet or frame: header fields and payload, either as the RFC-style 32-bit word diagram (IPv4, IPv6, TCP,
// UDP), a single row of byte fields (Ethernet), or the encapsulation staircase that shows application data
// wrapped in transport, IP and Ethernet headers on its way down the stack.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Pt, type Rect, type TextBox, COLORS, drawLabel, line, clamp01, tint } from "../../../kit";
import { camelKey, choice, convexHull, dashed, fitLines, isObj, onlyKeys, options, place, rectPts, text } from "./common";

export const card: AssetCard = {
  id: "packet",
  call: "kit.packet",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A network packet: IPv4, IPv6, TCP, UDP or Ethernet header fields and payload, or data wrapped in headers.",
  aliases: ["packet", "packet header", "ip header", "tcp header", "udp header", "ethernet frame", "frame", "encapsulation", "protocol header", "datagram", "segment"],
  answers: [
    "what is actually inside a packet sent over the internet",
    "how does data get wrapped in headers as it goes down the network layers",
    "what information is in an IP header",
    "how does a router know where to send my data",
  ],
  anchors: [
    { name: "header", note: "the middle of the header" },
    { name: "data", note: "the payload (the data carried)" },
    { name: "field1", note: "fields by number; each also answers to its name in camelCase: sourcePort, destinationAddress, timeToLive (ttl), flags" },
    { name: "sourcePort", note: "a field by name (tcp and udp)" },
    { name: "destinationPort", note: "a field by name (tcp and udp)" },
    { name: "sequenceNumber", note: "a field by name (tcp)" },
  ],
  params: [
    { name: "preset", note: "'ipv4', 'ipv6', 'tcp', 'udp' or 'ethernet': the real protocol's fields in order" },
    { name: "fields", note: "your own instead: [{name: 'Type', bits: 8}, ...] (32-bit rows) or [{name: 'Dest', bytes: 6}, ...] (one row)" },
    { name: "view", note: "'fields' (default) or 'encapsulation': data wrapped in transport, IP and Ethernet headers" },
    { name: "transport", note: "with encapsulation: 'tcp' (default) or 'udp'" },
    { name: "data", note: "what the payload is called, like 'HTTP request'", default: "'Data'" },
  ],
  facts: "IPv4: 20-byte header (5 words) plus options; TTL drops by 1 at each router. TCP: 20-byte header; flags are CWR ECE URG ACK PSH RST SYN FIN. UDP: 8-byte header. Ethernet II: 6-byte destination and source MACs, 2-byte EtherType, 46-1500 bytes payload, 4-byte FCS (preamble not shown).",
  example: "const p = kit.packet({preset: 'tcp'}); kit.leader('which app gets it, like 443 for HTTPS', p + '.destinationPort')",
};

interface Field { name: string; size: number; unit: "bits" | "bytes"; variable?: string; kind?: "options" | "data" }
type Preset = "ipv4" | "ipv6" | "tcp" | "udp" | "ethernet";

/** The real protocols' header fields, in order, with their sizes. */
export const PRESETS: Record<Preset, Field[]> = {
  ipv4: [
    { name: "Version", size: 4, unit: "bits" }, { name: "IHL", size: 4, unit: "bits" }, { name: "DSCP", size: 6, unit: "bits" }, { name: "ECN", size: 2, unit: "bits" },
    { name: "Total Length", size: 16, unit: "bits" }, { name: "Identification", size: 16, unit: "bits" }, { name: "Flags", size: 3, unit: "bits" },
    { name: "Fragment Offset", size: 13, unit: "bits" }, { name: "Time to Live", size: 8, unit: "bits" }, { name: "Protocol", size: 8, unit: "bits" },
    { name: "Header Checksum", size: 16, unit: "bits" }, { name: "Source Address", size: 32, unit: "bits" }, { name: "Destination Address", size: 32, unit: "bits" },
    { name: "Options (if IHL > 5)", size: 32, unit: "bits", kind: "options" },
  ],
  ipv6: [
    { name: "Version", size: 4, unit: "bits" }, { name: "Traffic Class", size: 8, unit: "bits" }, { name: "Flow Label", size: 20, unit: "bits" },
    { name: "Payload Length", size: 16, unit: "bits" }, { name: "Next Header", size: 8, unit: "bits" }, { name: "Hop Limit", size: 8, unit: "bits" },
    { name: "Source Address", size: 128, unit: "bits" }, { name: "Destination Address", size: 128, unit: "bits" },
  ],
  tcp: [
    { name: "Source Port", size: 16, unit: "bits" }, { name: "Destination Port", size: 16, unit: "bits" }, { name: "Sequence Number", size: 32, unit: "bits" },
    { name: "Acknowledgment Number", size: 32, unit: "bits" }, { name: "Data Offset", size: 4, unit: "bits" }, { name: "Reserved", size: 4, unit: "bits" },
    { name: "Flags", size: 8, unit: "bits" }, { name: "Window", size: 16, unit: "bits" }, { name: "Checksum", size: 16, unit: "bits" },
    { name: "Urgent Pointer", size: 16, unit: "bits" }, { name: "Options (if any)", size: 32, unit: "bits", kind: "options" },
  ],
  udp: [
    { name: "Source Port", size: 16, unit: "bits" }, { name: "Destination Port", size: 16, unit: "bits" },
    { name: "Length", size: 16, unit: "bits" }, { name: "Checksum", size: 16, unit: "bits" },
  ],
  ethernet: [
    { name: "Destination MAC", size: 6, unit: "bytes" }, { name: "Source MAC", size: 6, unit: "bytes" }, { name: "EtherType", size: 2, unit: "bytes" },
    { name: "Payload", size: 1500, unit: "bytes", variable: "46–1500 bytes", kind: "data" }, { name: "FCS", size: 4, unit: "bytes" },
  ],
};
const PRESET_NAMES: Record<string, Preset> = { ipv4: "ipv4", ip: "ipv4", ipv6: "ipv6", tcp: "tcp", udp: "udp", ethernet: "ethernet", eth: "ethernet", frame: "ethernet", "ethernet ii": "ethernet" };
const TINT: Record<Preset | "custom", keyof typeof COLORS> = { ipv4: "blue", ipv6: "blue", tcp: "teal", udp: "green", ethernet: "purple", custom: "teal" };
const ALIASES: Record<string, string> = { timeToLive: "ttl", internetHeaderLength: "ihl", ihl: "headerLength", destinationAddress: "destination", sourceAddress: "source", acknowledgmentNumber: "ackNumber", optionsIfIhl5: "options", optionsIfAny: "options", destinationMac: "destination", sourceMac: "source", fcs: "trailer" };
const USAGE = "kit.packet({preset: 'tcp'}) or kit.packet({view: 'encapsulation', data: 'HTTP request'})";

function readFields(v: unknown): Field[] {
  if (!Array.isArray(v) || v.length === 0 || v.length > 24) throw new Error("fields is a list of 1 to 24 {name, bits} or {name, bytes}: [{name: 'Type', bits: 8}]");
  const out = v.map((x) => {
    if (!isObj(x)) throw new Error("each field is {name, bits} or {name, bytes}, like {name: 'Port', bits: 16}");
    const name = text(x.name ?? x.label);
    if (name === undefined) throw new Error("each field needs a name: {name: 'Port', bits: 16}");
    const bits = Number(x.bits);
    const bytes = Number(x.bytes ?? x.size);
    if (Number.isFinite(bits) && bits > 0) return { name, size: Math.min(512, Math.round(bits)), unit: "bits" as const };
    if (Number.isFinite(bytes) && bytes > 0) return { name, size: Math.min(65535, Math.round(bytes)), unit: "bytes" as const };
    throw new Error(`field "${name}" needs a size: {name: '${name}', bits: 16} or {name: '${name}', bytes: 6}`);
  });
  if (new Set(out.map((f) => f.unit)).size > 1) throw new Error("give every field in bits, or every field in bytes, not a mix");
  return out;
}

export function packet(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  const a = options(typeof o === "string" ? { preset: o } : o, more, USAGE);
  onlyKeys(a, ["preset", "protocol", "fields", "view", "transport", "data", "payload"], "packet");
  const view = choice(a.view, ["fields", "encapsulation"] as const, "fields", "view");
  const dataName = text(a.data ?? a.payload) ?? "Data";
  if (view === "encapsulation") {
    const transport = choice(a.transport, ["tcp", "udp"] as const, "tcp", "transport");
    return kit.add("packet", [a], place(a), 2, (r) => encapsulation(kit, r, transport, dataName), "full");
  }
  let fields: Field[];
  let preset: Preset | "custom" = "custom";
  const pName = text(a.preset ?? a.protocol);
  if (pName !== undefined) {
    const key = pName.toLowerCase();
    preset = PRESET_NAMES[key] ?? PRESET_NAMES[choice(key, Object.keys(PRESET_NAMES), "tcp", "preset")];
    fields = PRESETS[preset];
  } else if (a.fields !== undefined) fields = readFields(a.fields);
  else throw new Error(`packet needs a preset or fields: ${USAGE}`);
  const color = COLORS[TINT[preset]];
  return kit.add("packet", [a], place(a), 1.4, (r) => (fields[0].unit === "bits" ? words(kit, r, fields, color, dataName) : row(kit, r, fields, color, dataName)), "full");
}

interface Cell { f: Field; i: number; rect: Rect; texts: TextBox[]; dashedEdge: boolean; data?: boolean }

function finish(cells: Cell[], extra: TextBox[], extraPts: Pt[], draw: (c: CanvasRenderingContext2D, p: number) => void, anchors: Record<string, Pt>) {
  const texts = [...cells.flatMap((c) => c.texts), ...extra];
  const all = [...cells.flatMap((c) => rectPts(c.rect)), ...texts.flatMap((t) => rectPts(t.rect)), ...extraPts];
  const xs = all.map((p) => p[0]);
  const ys = all.map((p) => p[1]);
  return { bounds: { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) }, texts, hull: convexHull(all), anchors, draw };
}

function nameAnchors(cells: Cell[], anchors: Record<string, Pt>): void {
  cells.forEach((cell, k) => {
    const at: Pt = [cell.rect.x + cell.rect.w / 2, cell.rect.y + Math.min(10, cell.rect.h * 0.2)];
    if (!cell.data) anchors[`field${k + 1}`] = at;
    const key = camelKey(cell.f.name);
    if (key && !(key in anchors)) anchors[key] = at;
    const alias = ALIASES[key];
    if (alias && !(alias in anchors)) anchors[alias] = at;
  });
}

/** The RFC word diagram: 32 bits a row, a bit ruler on top, the payload as an open-ended row below. */
function words(kit: Kit, r: Rect, fields: Field[], color: string, dataName: string) {
  const headerBits = fields.reduce((s, f) => s + f.size, 0);
  const rows = Math.ceil(headerBits / 32) + 1;
  const ruler = 30;
  const h = Math.max(34, Math.min(64, (r.h - ruler - 8) / rows));
  const w = Math.min(r.w, 1000, h * 18);
  const bit = w / 32;
  const x0 = r.x + (r.w - w) / 2;
  const y0 = r.y + (r.h - (ruler + rows * h)) / 2 + ruler;
  const size = Math.max(16, Math.min(24, h * 0.4));
  const cells: Cell[] = [];
  let at = 0;
  fields.forEach((f, i) => {
    // Each piece of the field on each row it crosses; a field of whole rows is one tall box.
    const pieces: Rect[] = [];
    let left = f.size;
    let o = at;
    while (left > 0) {
      const rowI = Math.floor(o / 32);
      const col = o % 32;
      const take = Math.min(left, 32 - col);
      pieces.push({ x: x0 + col * bit, y: y0 + rowI * h, w: take * bit, h });
      o += take;
      left -= take;
    }
    at += f.size;
    const merged = at % 32 === 0 && (at - f.size) % 32 === 0 && pieces.length > 1
      ? [{ x: pieces[0].x, y: pieces[0].y, w: pieces[0].w, h: pieces.length * h }] : pieces;
    const big = merged.reduce((m, p) => (p.w * p.h > m.w * m.h ? p : m), merged[0]);
    merged.forEach((p) => {
      const set = (name: string): TextBox[] => fitLines(kit, name, p.x + p.w / 2, p.y + p.h / 2, p.w - 6, p.h - 4, { size, weight: 600, maxLines: 2, on: tint(color, 0.8) });
      let texts = p === big ? set(f.name) : [];
      // A field too narrow for its name shows its initials, as RFC diagrams do (the anchor keeps the full name).
      if (texts.some((t) => t.tooLong)) {
        const short = f.name.split(/[^A-Za-z0-9]+/).filter(Boolean).map((wd) => wd[0].toUpperCase()).join("");
        const alt = set(short);
        if (!alt.some((t) => t.tooLong)) texts = alt;
      }
      cells.push({ f, i, rect: p, texts, dashedEdge: f.kind === "options" });
    });
  });
  const dataRect: Rect = { x: x0, y: y0 + (rows - 1) * h, w, h };
  const dataCell: Cell = { f: { name: dataName, size: 0, unit: "bits" }, i: fields.length, rect: dataRect, texts: fitLines(kit, `${dataName} (payload)`, x0 + w / 2, dataRect.y + h / 2, w - 20, h - 4, { size, weight: 700, on: tint(COLORS.gold, 0.75) }), dashedEdge: true, data: true };
  const marks = [0, 8, 16, 24, 31].map((b) => kit.text(kit.measure, String(b), x0 + (b + 0.5) * bit, y0 - ruler + 10, { size: 16, weight: 600, color: COLORS.grey }));
  const anchors: Record<string, Pt> = {};
  // One anchor per field (pieces share their field's first piece).
  const firsts = cells.filter((c, k) => cells.findIndex((d) => d.i === c.i) === k);
  nameAnchors(firsts, anchors);
  anchors.header = [x0 + w / 2, y0 + ((rows - 1) * h) / 2];
  anchors.data = [x0 + w / 2, dataRect.y + Math.min(10, h * 0.2)];
  anchors.payload = anchors.data;
  const all = [...cells, dataCell];
  return finish(all, marks, [[x0, y0 - ruler], [x0 + w, y0 - ruler]], (c, p) => {
    const k0 = clamp01(p / 0.3);
    c.globalAlpha = k0;
    for (let b = 0; b <= 32; b++) line(c, [[x0 + b * bit, y0 - 6], [x0 + b * bit, y0 - (b % 8 === 0 ? 14 : 9)]], COLORS.grey, 1.5);
    c.globalAlpha = 1;
    for (const t of marks) drawLabel(c, t, k0);
    all.forEach((cell, k) => {
      const kk = clamp01((p - 0.2 - (k / all.length) * 0.6) / 0.2);
      if (kk <= 0) return;
      c.globalAlpha = kk;
      const fill = cell.data ? tint(COLORS.gold, 0.75) : tint(color, 0.8);
      c.fillStyle = fill;
      c.fillRect(cell.rect.x, cell.rect.y, cell.rect.w, cell.rect.h);
      const R = cell.rect;
      if (cell.dashedEdge) {
        line(c, [[R.x, R.y + R.h], [R.x, R.y], [R.x + R.w, R.y], [R.x + R.w, R.y + R.h]], COLORS.ink, 2.5);
        dashed(c, [[R.x, R.y + R.h], [R.x + R.w, R.y + R.h]], COLORS.ink, 2.5, [8, 7]);
      } else {
        c.strokeStyle = COLORS.ink;
        c.lineWidth = 2.5;
        c.strokeRect(R.x, R.y, R.w, R.h);
      }
      c.globalAlpha = 1;
      for (const t of cell.texts) drawLabel(c, t, kk);
    });
  }, anchors);
}

/** One row of byte fields with their sizes under them; widths grow with size but every name fits. */
function row(kit: Kit, r: Rect, fields: Field[], color: string, dataName: string) {
  const list = fields.some((f) => f.kind === "data") ? fields : [...fields, { name: dataName, size: 0, unit: "bytes" as const, variable: "any size", kind: "data" as const }];
  const h = Math.max(56, Math.min(110, r.h * 0.3));
  const size = Math.max(16, Math.min(24, h * 0.3));
  const want = list.map((f) => {
    const named = Math.max(...f.name.split(" ").map((wd) => kit.text(kit.measure, wd, 0, 0, { size, weight: 600 }).rect.w)) + 18;
    return Math.max(named, f.kind === "data" ? 260 : 40 + Math.sqrt(f.size) * 26);
  });
  const sum = want.reduce((s, v) => s + v, 0);
  const W = Math.min(r.w, Math.max(sum, r.w * 0.7));
  const k = W / sum;
  let x = r.x + (r.w - W) / 2;
  const y = r.y + (r.h - h) / 2 - 12;
  const cells: Cell[] = list.map((f, i) => {
    const rect: Rect = { x, y, w: want[i] * k, h };
    x += rect.w;
    const data = f.kind === "data";
    return { f, i, rect, texts: fitLines(kit, data && f.name === "Payload" && dataName !== "Data" ? dataName : f.name, rect.x + rect.w / 2, y + h / 2, rect.w - 10, h - 6, { size, weight: 600, maxLines: 2, on: tint(data ? COLORS.gold : color, 0.78) }), dashedEdge: false, data };
  });
  const sizes = cells.map((c) => kit.text(kit.measure, c.f.variable ?? `${c.f.size} ${c.f.size === 1 ? "byte" : "bytes"}`, c.rect.x + c.rect.w / 2, y + h + 18, { size: 18, weight: 600, color: COLORS.grey, max: c.rect.w - 4 }));
  const anchors: Record<string, Pt> = {};
  nameAnchors(cells, anchors);
  const head = cells.filter((c) => !c.data);
  const dataCell = cells.find((c) => c.data) as Cell;
  anchors.header = [head[0].rect.x + (head.filter((c) => c.rect.x < dataCell.rect.x).reduce((s, c) => s + c.rect.w, 0)) / 2, y + 10];
  anchors.data = [dataCell.rect.x + dataCell.rect.w / 2, y + 10];
  anchors.payload = anchors.data;
  return finish(cells, sizes, [], (c, p) => {
    cells.forEach((cell, i) => {
      const kk = clamp01((p - (i / cells.length) * 0.7) / 0.3);
      if (kk <= 0) return;
      c.globalAlpha = kk;
      c.fillStyle = tint(cell.data ? COLORS.gold : color, 0.78);
      c.fillRect(cell.rect.x, cell.rect.y, cell.rect.w, cell.rect.h);
      c.strokeStyle = COLORS.ink;
      c.lineWidth = 2.5;
      c.strokeRect(cell.rect.x, cell.rect.y, cell.rect.w, cell.rect.h);
      c.globalAlpha = 1;
      for (const t of cell.texts) drawLabel(c, t, kk);
      drawLabel(c, sizes[i], kk);
    });
  }, anchors);
}

/** The staircase: data, then a transport header on it, then IP, then an Ethernet header and trailer. */
function encapsulation(kit: Kit, r: Rect, transport: "tcp" | "udp", dataName: string) {
  const layers = [
    { layer: "Application", pdu: "data", parts: [] as string[] },
    { layer: "Transport", pdu: transport === "tcp" ? "segment" : "datagram", parts: [transport === "tcp" ? "TCP header" : "UDP header"] },
    { layer: "Network", pdu: "packet", parts: ["IP header"] },
    { layer: "Link", pdu: "frame", parts: ["Ethernet header"] },
  ];
  const colors = { data: COLORS.gold, transport: transport === "tcp" ? COLORS.teal : COLORS.green, ip: COLORS.blue, eth: COLORS.purple };
  const rowH = Math.max(44, Math.min(70, (r.h - 30) / 4.6));
  const gap = (r.h - rowH * 4) / 4;
  const labelW = Math.min(230, r.w * 0.22);
  const size = Math.max(16, Math.min(22, rowH * 0.34));
  const room = r.w - labelW - 16;
  // Widths: each header the same, the data a bit wider, the trailer narrow.
  const hw = Math.min(170, room / 5.4);
  const dw = Math.min(260, hw * 1.5);
  const tw = hw * 0.6;
  const total = 3 * hw + dw + tw;
  const xData = r.x + labelW + 16 + (room - total) / 2 + 3 * hw;
  const top = r.y + gap / 2;
  interface Seg { name: string; rect: Rect; color: string; carried: boolean }
  const rows: { segs: Seg[]; y: number; label: TextBox[] }[] = layers.map((L, i) => {
    const y = top + i * (rowH + gap);
    const segs: Seg[] = [];
    const add = (name: string, x: number, w: number, color: string, carried: boolean): void => { segs.push({ name, rect: { x, y, w, h: rowH }, color, carried }); };
    add(dataName, xData, dw, colors.data, i > 0);
    if (i >= 1) add(layers[1].parts[0], xData - hw, hw, colors.transport, i > 1);
    if (i >= 2) add("IP header", xData - 2 * hw, hw, colors.ip, i > 2);
    if (i >= 3) { add("Ethernet header", xData - 3 * hw, hw, colors.eth, false); add("FCS", xData + dw, tw, colors.eth, false); }
    const label = [
      kit.text(kit.measure, L.layer, r.x + labelW, y + rowH * 0.3, { size: size + 2, weight: 700, align: "right", max: labelW }),
      kit.text(kit.measure, L.pdu, r.x + labelW, y + rowH * 0.78, { size: size - 2, weight: 600, color: COLORS.grey, align: "right", max: labelW }),
    ];
    return { segs, y, label };
  });
  const cells: Cell[] = rows.flatMap((rw) => rw.segs.map((s, k) => ({
    f: { name: s.name, size: 0, unit: "bytes" as const }, i: k, rect: s.rect, dashedEdge: false, data: s.name === dataName,
    texts: fitLines(kit, s.name, s.rect.x + s.rect.w / 2, s.rect.y + s.rect.h / 2, s.rect.w - 10, s.rect.h - 6, { size, weight: 600, maxLines: 2, color: s.carried ? COLORS.grey : COLORS.ink, on: tint(s.color, s.carried ? 0.9 : 0.72) }),
  })));
  const segOf = new Map(cells.map((c, k) => [c, rows.flatMap((rw) => rw.segs)[k]]));
  const pick = (row: number, name: string): Rect => rows[row].segs.find((s) => s.name === name)?.rect ?? rows[row].segs[0].rect;
  const pin = (rc: Rect): Pt => [rc.x + rc.w / 2, rc.y + Math.min(10, rc.h * 0.2)];
  const tName = transport === "tcp" ? "tcpHeader" : "udpHeader";
  const anchors: Record<string, Pt> = {
    data: pin(pick(0, dataName)),
    transportHeader: pin(pick(1, layers[1].parts[0])),
    [tName]: pin(pick(1, layers[1].parts[0])),
    ipHeader: pin(pick(2, "IP header")),
    ethernetHeader: pin(pick(3, "Ethernet header")),
    trailer: pin(pick(3, "FCS")),
    fcs: pin(pick(3, "FCS")),
    application: [xData + dw / 2, rows[0].y + rowH / 2],
    segment: [xData, rows[1].y + rowH / 2],
    packet: [xData - hw, rows[2].y + rowH / 2],
    frame: [xData - hw, rows[3].y + rowH / 2],
  };
  // Guides: the whole row above drops into the row below as its payload.
  const guides: Pt[][] = [];
  for (let i = 0; i < 3; i++) {
    const segs = rows[i].segs;
    const x1 = Math.min(...segs.map((s) => s.rect.x));
    const x2 = Math.max(...segs.map((s) => s.rect.x + s.rect.w));
    const y1 = rows[i].y + rowH;
    const y2 = rows[i + 1].y;
    guides.push([[x1, y1], [x1, y2]], [[x2, y1], [x2, y2]]);
  }
  const labels = rows.flatMap((rw) => rw.label);
  return finish(cells, labels, [], (c, p) => {
    rows.forEach((rw, i) => {
      const kk = clamp01((p - i * 0.22) / 0.2);
      if (kk <= 0) return;
      if (i > 0) for (const g of guides.slice((i - 1) * 2, i * 2)) dashed(c, g, COLORS.grey, 2, [6, 6]);
      for (const cell of cells.filter((cc) => cc.rect.y === rw.y)) {
        const s = segOf.get(cell) as Seg;
        c.globalAlpha = kk;
        c.fillStyle = tint(s.color, s.carried ? 0.9 : 0.72);
        c.fillRect(cell.rect.x, cell.rect.y + (1 - kk) * 10, cell.rect.w, cell.rect.h);
        c.strokeStyle = s.carried ? COLORS.grey : COLORS.ink;
        c.lineWidth = 2.5;
        c.strokeRect(cell.rect.x, cell.rect.y + (1 - kk) * 10, cell.rect.w, cell.rect.h);
        c.globalAlpha = 1;
        for (const t of cell.texts) drawLabel(c, t, kk, (1 - kk) * 10);
      }
      for (const t of rw.label) drawLabel(c, t, kk);
    });
  }, anchors);
}

export const asset: Asset2d = {
  card,
  build: packet,
  gallery: [
    "const p = kit.packet({preset: 'ipv4'}); kit.leader('drops by 1 at every router', p + '.ttl'); kit.leader('where it is going', p + '.destinationAddress')",
    "kit.title('Wrapping data for the trip'); const p = kit.packet({view: 'encapsulation', data: 'HTTP request'}); kit.leader('added last, removed first', p + '.ethernetHeader'); kit.caption('Each layer adds its own header; the receiver peels them off in reverse')",
    "kit.packet({preset: 'ethernet'}); kit.caption('An Ethernet frame on the wire')",
    "kit.packet({preset: 'udp', slot: 'left-half', data: 'DNS query'}); kit.packet({preset: 'ipv6', slot: 'right-half'})",
    "kit.packet({fields: [{name: 'Start', bits: 1}, {name: 'Address', bits: 7}, {name: 'R/W', bits: 1}, {name: 'Length', bits: 15}, {name: 'CRC', bits: 8}], data: 'Message'}); kit.title('A made-up 32-bit sensor message')",
    "kit.packet({view: 'encapsulation', transport: 'udp', data: 'Video frame', slot: 'left-half'})",
  ],
};
