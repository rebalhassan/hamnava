// A computer network: devices drawn as recognisable icons and joined by cables (solid) or Wi-Fi (dashed),
// laid out as a named topology (star, bus, ring, mesh, tree) or from a list of nodes and links, with packets
// that can travel a route between two devices.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Pt, type Rect, type TextBox, COLORS, drawLabel, line, paint, clamp01, tint, edgePoint } from "../../../kit";
import { arrange } from "./tree";
import { type Device, ASPECT, DEVICES, deviceWord, drawDevice, guessDevice } from "./devices";
import {
  along, anchorKey, choice, solid, dashed, int, isObj, lookup, onlyKeys, options, pathLength, place, rectPts, text, textRect,
} from "./common";

export const card: AssetCard = {
  id: "network",
  call: "kit.network",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A computer network of device icons and links: star, bus, ring, mesh or tree, or your own nodes and links.",
  aliases: ["network topology", "lan", "home network", "computer network", "star topology", "mesh network", "ring network", "bus topology", "router and switch", "wifi network", "internet connection"],
  answers: [
    "how does my home wifi connect to the internet",
    "what is the difference between a star and a mesh network",
    "what does a router actually do",
    "how does data get from my laptop to a website",
  ],
  anchors: [
    { name: "center", note: "the hub of a star, the middle of a bus, else the middle of the picture" },
    { name: "node1", note: "devices by number in the order given; each device also answers to its own name ('Router', 'PC 1')" },
    { name: "node2", note: "the second device" },
    { name: "link1", note: "the middle of each cable or Wi-Fi link, by number" },
  ],
  params: [
    { name: "topology", note: "'star', 'bus', 'ring', 'mesh' or 'tree'; with no nodes it draws a typical example" },
    { name: "nodes", note: "device names, or {name, type}; type is guessed from the name (laptop, phone, desktop, server, router, switch, ap, cloud, firewall)" },
    { name: "links", note: "with no topology: pairs to join, ['Router', 'Laptop'] or 'Router - Laptop'; Wi-Fi links (to an ap) are dashed" },
    { name: "packet", note: "[from, to] to send a packet along the route between two devices, again and again; packets takes a list of routes" },
    { name: "count", note: "devices in a default topology", range: [3, 8], default: "5" },
  ],
  facts: "Star: every device cables to one switch. Bus: one shared backbone with terminators. Ring: each device joins two neighbours. Mesh: every pair joined. Tree: a router feeds switches that feed devices. Packets follow the fewest-hop route.",
  example: "const n = kit.network({topology: 'star', packet: ['PC 1', 'Server']}); kit.leader('every cable runs to the switch', n + '.Switch')",
};

const TOPOLOGIES = ["star", "bus", "ring", "mesh", "tree"] as const;
type Topology = typeof TOPOLOGIES[number];
const USAGE = "kit.network({topology: 'star'}) or kit.network({nodes: ['Internet', 'Router', 'Laptop', 'Phone'], links: [['Internet', 'Router'], ['Router', 'Laptop'], ['Router', 'Phone']]})";
const LIMIT: Record<Topology | "graph", number> = { star: 10, bus: 8, ring: 8, mesh: 6, tree: 12, graph: 12 };

interface NodeIn { name: string; type: Device }
interface Link { a: number; b: number; wireless: boolean }

const DEFAULTS: Record<Topology, (n: number) => string[]> = {
  star: (n) => ["Switch", ...["PC 1", "PC 2", "Laptop", "Server", "PC 3", "PC 4", "PC 5"].slice(0, n)],
  bus: (n) => ["PC 1", "PC 2", "Server", "Laptop", "PC 3", "PC 4", "PC 5", "PC 6"].slice(0, n),
  ring: (n) => ["PC 1", "PC 2", "Server", "Laptop", "PC 3", "PC 4", "PC 5", "PC 6"].slice(0, n),
  mesh: (n) => ["Router A", "Router B", "Router C", "Router D", "Router E", "Router F"].slice(0, Math.min(6, n)),
  tree: () => ["Router", "Switch 1", "Switch 2", "PC 1", "PC 2", "PC 3", "Laptop"],
};

function readNodes(v: unknown): NodeIn[] {
  if (!Array.isArray(v) || v.length === 0) throw new Error(`nodes must be a list of device names: ${USAGE}`);
  return v.map((x) => {
    const name = text(x) ?? (isObj(x) ? text(x.name ?? x.label ?? x.id) : undefined);
    if (name === undefined) throw new Error("each node is a name like 'Laptop' or {name: 'My PC', type: 'desktop'}");
    let type = guessDevice(name);
    if (isObj(x) && x.type !== undefined) {
      const t = deviceWord(String(x.type));
      if (!t) choice(x.type, DEVICES, "desktop", "device type");
      type = t ?? type;
    }
    return { name, type };
  });
}

function readLinks(v: unknown, names: string[]): Link[] {
  if (!Array.isArray(v)) throw new Error("links must be a list of pairs: [['Router', 'Laptop'], 'Router - Phone']");
  return v.map((x) => {
    let pair: unknown[] | undefined;
    let wireless: boolean | undefined;
    if (Array.isArray(x)) pair = x;
    else if (typeof x === "string") pair = x.split(/\s*(?:<->|<-->|-->|->|—|–|-|\bto\b|,)\s*/).filter(Boolean);
    else if (isObj(x)) {
      pair = [x.from ?? x.a ?? x.source, x.to ?? x.b ?? x.target];
      if (typeof x.wireless === "boolean") wireless = x.wireless;
      if (x.type === "wifi" || x.type === "wireless") wireless = true;
    }
    if (!pair || pair.length !== 2 || pair.some((s) => text(s) === undefined)) {
      throw new Error(`each link joins two devices: ['Router', 'Laptop'] or 'Router - Laptop' (got ${JSON.stringify(x)})`);
    }
    const a = names.indexOf(lookup(text(pair[0]) as string, names, "device"));
    const b = names.indexOf(lookup(text(pair[1]) as string, names, "device"));
    if (a === b) throw new Error(`a link joins two different devices, not ${names[a]} to itself`);
    return { a, b, wireless: wireless ?? false };
  });
}

/** Links a topology implies for nodes in order (star and tree: the first node is the hub or root). */
function topoLinks(t: Topology, nodes: NodeIn[]): Link[] {
  const n = nodes.length;
  const out: Link[] = [];
  const add = (a: number, b: number): void => { out.push({ a, b, wireless: false }); };
  if (t === "star") for (let i = 1; i < n; i++) add(0, i);
  if (t === "ring") for (let i = 0; i < n; i++) add(i, (i + 1) % n);
  if (t === "mesh") for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) add(i, j);
  if (t === "tree") {
    const infra = nodes.map((nd, i) => ({ nd, i })).filter(({ nd, i }) => i > 0 && ["switch", "router", "ap", "firewall"].includes(nd.type));
    const ends = nodes.map((nd, i) => ({ nd, i })).filter(({ i }) => i > 0 && !infra.some((f) => f.i === i));
    for (const f of infra) add(0, f.i);
    if (infra.length === 0) for (const e of ends) add(0, e.i);
    else ends.forEach((e, k) => add(infra[Math.min(infra.length - 1, Math.floor((k * infra.length) / ends.length))].i, e.i));
  }
  return out;
}

/** Fewest-hop route from a to b over the links, as node indices. */
export function route(n: number, links: Link[], a: number, b: number): number[] | null {
  const prev = new Array<number>(n).fill(-1);
  const seen = new Array<boolean>(n).fill(false);
  const queue = [a];
  seen[a] = true;
  while (queue.length) {
    const u = queue.shift() as number;
    if (u === b) break;
    for (const l of links) {
      const v = l.a === u ? l.b : l.b === u ? l.a : -1;
      if (v >= 0 && !seen[v]) { seen[v] = true; prev[v] = u; queue.push(v); }
    }
  }
  if (!seen[b]) return null;
  const path = [b];
  while (path[0] !== a) path.unshift(prev[path[0]]);
  return path;
}

interface Spot { at: Pt; label: "above" | "below" }

/** Node centres in `r` for each layout, in board pixels, and where each label goes. */
function positions(layout: Topology | "graph", nodes: NodeIn[], links: Link[], r: Rect, s: number, labelH: number): { spots: Spot[]; bus?: [Pt, Pt] } {
  const n = nodes.length;
  const [cx, cy] = [r.x + r.w / 2, r.y + r.h / 2];
  const maxW = Math.max(...nodes.map((nd) => ASPECT[nd.type] * s));
  if (layout === "star" || layout === "ring" || layout === "mesh") {
    const ring = layout === "star" ? nodes.slice(1) : nodes;
    const m = ring.length;
    const ry = Math.max(40, r.h / 2 - (s / 2 + labelH + 6));
    const rx = Math.max(60, Math.min(r.w / 2 - maxW / 2 - 40, ry * (m <= 3 ? 1.25 : 1.6)));
    // Keep the bottom of the ring clear when the hub's label hangs below it.
    const start = -Math.PI / 2 + (m % 2 === 0 ? Math.PI / m : 0);
    // A star's leaves sit on two side arcs, so the hub's label and notes about it have room above and below.
    const side = (i: number): number => {
      const right = Math.ceil(m / 2);
      const [k, j, mid] = i < right ? [right, i, 0] : [m - right, i - right, Math.PI];
      const step = k > 1 ? Math.min(Math.PI / 4.2, (Math.PI * 0.62) / (k - 1)) : 0;
      return mid + (mid === 0 ? 1 : -1) * (j - (k - 1) / 2) * step;
    };
    const spots: Spot[] = ring.map((_, i) => {
      const a = layout === "star" && m > 2 ? side(i) : start + (i / m) * Math.PI * 2;
      const at: Pt = [cx + rx * Math.cos(a), cy + ry * Math.sin(a)];
      return { at, label: Math.sin(a) < -0.2 ? "above" : "below" };
    });
    return { spots: layout === "star" ? [{ at: [cx, cy], label: "below" }, ...spots] : spots };
  }
  if (layout === "bus") {
    const sp = Math.min(230, (r.w - 40) / n);
    const x0 = cx - (sp * (n - 1)) / 2;
    const drop = Math.min(110, Math.max(46, r.h / 2 - s - labelH - 10));
    const spots: Spot[] = nodes.map((_, i) => {
      const up = i % 2 === 0;
      return { at: [x0 + i * sp, up ? cy - drop - s / 2 : cy + drop + s / 2] as Pt, label: up ? "above" : "below" };
    });
    return { spots, bus: [[x0 - sp * 0.45, cy], [x0 + (n - 1) * sp + sp * 0.45, cy]] };
  }
  const { grid, cols, rows } = layered(nodes, links);
  const cell = cells(r, cols, rows);
  const [across, down] = cell.sideways ? [rows, cols] : [cols, rows];
  const x0 = cx - (cell.w * across) / 2;
  const y0 = cy - (cell.h * down) / 2;
  return {
    spots: grid.map(([gx, gy]) => {
      const [u, v] = cell.sideways ? [gy, gx] : [gx, gy];
      return { at: [x0 + (u + 0.5) * cell.w, y0 + (v + 0.5) * cell.h - labelH / 2] as Pt, label: "below" as const };
    }),
  };
}

/** The cell each device gets in a layered drawing: levels top to bottom, or left to right when the tree is deeper
 *  than it is wide (a chain like internet, firewall, router, Wi-Fi). */
function cells(r: Rect, cols: number, rows: number): { w: number; h: number; sideways: boolean } {
  const fit = (across: number, down: number): { w: number; h: number } => ({ w: Math.min(230, r.w / across), h: Math.min(200, r.h / Math.max(1, down)) });
  const tall = fit(cols, rows);
  const wide = fit(rows, cols);
  const score = (c: { w: number; h: number }): number => Math.min(c.w / 160, c.h / 125);
  return score(wide) > score(tall) * 1.15 ? { ...wide, sideways: true } : { ...tall, sideways: false };
}

/** Grid spots (column, row) for a layered drawing: a spanning tree from the root (the internet, else a firewall or
 *  router, else the best-linked node), parents centred over their children. */
function layered(nodes: NodeIn[], links: Link[]): { grid: Pt[]; cols: number; rows: number } {
  const n = nodes.length;
  const degree = nodes.map((_, i) => links.filter((l) => l.a === i || l.b === i).length);
  const rank = (t: Device): number => ({ cloud: 0, firewall: 1, router: 2, switch: 3, ap: 4 } as Record<string, number>)[t] ?? 9;
  const root = nodes.map((_, i) => i).sort((a, b) => rank(nodes[a].type) - rank(nodes[b].type) || degree[b] - degree[a] || a - b)[0];
  interface TN { label: string; kids: TN[]; binary: boolean; i: number }
  const made: (TN | undefined)[] = [];
  const mk = (i: number): TN => { const t: TN = { label: String(i), kids: [], binary: false, i }; made[i] = t; return t; };
  const top: TN = { label: "top", kids: [], binary: false, i: -1 };
  for (let start = root, guard = 0; start >= 0 && guard < n; guard++) {
    const t = mk(start);
    top.kids.push(t);
    const queue = [t];
    while (queue.length) {
      const u = queue.shift() as TN;
      for (const l of links) {
        const v = l.a === u.i ? l.b : l.b === u.i ? l.a : -1;
        if (v >= 0 && !made[v]) { const k = mk(v); u.kids.push(k); queue.push(k); }
      }
    }
    start = nodes.findIndex((_, i) => !made[i]);
  }
  const { list, cols, levels } = arrange(top);
  const grid: Pt[] = new Array(n);
  for (const p of list) {
    const i = (p.node as unknown as TN).i;
    if (i >= 0) grid[i] = [p.x, p.depth - 1];
  }
  return { grid, cols, rows: levels - 1 };
}

/** The icon size for `count` nodes in `r`. */
function iconSize(layout: Topology | "graph", count: number, r: Rect): number {
  const byCount = layout === "star" ? 92 - count * 3 : layout === "mesh" ? 84 : layout === "bus" ? 80 - count * 2 : 84 - count * 2;
  const byRoom = Math.min(r.h, r.w) * 0.2;
  return Math.max(34, Math.min(byCount, byRoom, 84));
}

export function network(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  const a = options(o, more, USAGE);
  onlyKeys(a, ["topology", "nodes", "links", "packet", "packets", "count"], "network");
  if (a.topology === undefined && a.nodes === undefined) throw new Error(`network needs a topology or nodes: ${USAGE}`);
  const topology = a.topology === undefined ? undefined : choice(a.topology, TOPOLOGIES, "star", "topology");
  const count = int(a.count, 3, 8, 5);
  const nodes = a.nodes !== undefined ? readNodes(a.nodes) : readNodes(DEFAULTS[topology as Topology](count));
  const layout: Topology | "graph" = topology ?? "graph";
  if (nodes.length < 2) throw new Error("a network needs at least 2 devices");
  if (nodes.length > LIMIT[layout]) throw new Error(`at most ${LIMIT[layout]} devices fit a ${layout === "graph" ? "network" : layout}: draw fewer`);
  const names = nodes.map((nd) => nd.name);
  const dup = names.find((nm, i) => names.indexOf(nm) !== i);
  if (dup) throw new Error(`two devices are called "${dup}": name them apart, like 'PC 1' and 'PC 2'`);
  let links: Link[];
  if (a.links !== undefined) links = readLinks(a.links, names);
  else if (topology) links = topoLinks(topology, nodes);
  else throw new Error(`with nodes and no topology, say which are joined: links: [['Router', 'Laptop']]: ${USAGE}`);
  if (topology === "bus" && a.links !== undefined) throw new Error("a bus joins every device to one backbone: leave out links");
  for (const l of links) {
    const ends = [nodes[l.a].type, nodes[l.b].type];
    if (ends.includes("ap") && !ends.every((t) => t === "ap" || t === "router" || t === "switch" || t === "firewall")) l.wireless = true;
  }
  // Routes for packets.
  const rawRoutes: unknown[] = a.packets !== undefined ? (Array.isArray(a.packets) ? a.packets : [a.packets]) : a.packet !== undefined ? [a.packet] : [];
  const routes = rawRoutes.slice(0, 3).map((v) => {
    let pair: unknown[] | undefined;
    if (v === true) pair = [names[layout === "star" || layout === "tree" ? 1 : 0], names[names.length - 1]];
    else if (Array.isArray(v)) pair = v;
    else if (typeof v === "string") pair = v.split(/\s*(?:->|-->|—|–|-|\bto\b|,)\s*/).filter(Boolean);
    else if (isObj(v)) pair = [v.from, v.to];
    if (!pair || pair.length !== 2) throw new Error("packet is [from, to], like packet: ['Laptop', 'Server']");
    const [from, to] = pair.map((s) => names.indexOf(lookup(text(s) ?? "", names, "device")));
    if (topology === "bus") return [from, to];
    const path = route(nodes.length, links, from, to);
    if (!path) throw new Error(`no links join ${names[from]} and ${names[to]}, so a packet cannot travel between them`);
    return path;
  });
  const accent = paint(typeof a.color === "string" ? a.color : undefined, "gold");
  const loops = routes.length > 0;

  return kit.add("network", [a], place(a), 1.4, (r) => {
    let s = iconSize(layout, nodes.length, r);
    if (layout === "graph" || layout === "tree") {
      const L = layered(nodes, links);
      const cell = cells(r, L.cols, L.rows);
      s = Math.max(34, Math.min(80, cell.h * 0.62 - 18, cell.w * 0.42));
    }
    const size = Math.max(17, Math.min(24, s * 0.34));
    const labelH = size * 1.24;
    const { spots, bus } = positions(layout, nodes, links, r, s, labelH);
    const cellW = layout === "bus" ? Math.min(230, (r.w - 40) / nodes.length) - 8 : 200;
    const placed = nodes.map((nd, i) => {
      const { at, label } = spots[i];
      const w = ASPECT[nd.type] * s;
      const icon: Rect = { x: at[0] - w / 2, y: at[1] - s / 2, w, h: s };
      const ty = label === "above" ? icon.y - 4 - labelH / 2 : icon.y + icon.h + 4 + labelH / 2;
      const t = kit.text(kit.measure, nd.name, at[0], ty, { size, weight: 600, max: cellW });
      const outer = textRect([t, { rect: icon } as TextBox]);
      return { nd, at, icon, t, outer };
    });
    const linkPts = links.map((l): Pt[] => {
      if (bus) return [];
      const [pa, pb] = [placed[l.a], placed[l.b]];
      return [edgePoint(pa.outer, pb.at, 8), edgePoint(pb.outer, pa.at, 8)];
    });
    // Bus drops: from each icon's edge facing the backbone down (or up) to it.
    const drops: Pt[][] = bus ? placed.map((pn) => {
      const up = pn.at[1] < bus[0][1];
      return [[pn.at[0], up ? pn.icon.y + pn.icon.h + 2 : pn.icon.y - 2], [pn.at[0], bus[0][1]]];
    }) : [];
    const trips = routes.map((path) => {
      if (bus) {
        const [pa, pb] = [placed[path[0]], placed[path[1]]];
        return [pa.at, [pa.at[0], bus[0][1]], [pb.at[0], bus[0][1]], pb.at] as Pt[];
      }
      const pts: Pt[] = [placed[path[0]].at];
      for (let k = 1; k < path.length; k++) {
        const li = links.findIndex((l) => (l.a === path[k - 1] && l.b === path[k]) || (l.b === path[k - 1] && l.a === path[k]));
        const seg = linkPts[li];
        const fwd = links[li].a === path[k - 1];
        pts.push(...(fwd ? seg : [...seg].reverse()), placed[path[k]].at);
      }
      return pts;
    });
    const texts = placed.map((pn) => pn.t);
    const anchors: Record<string, Pt> = {};
    placed.forEach((pn, i) => {
      anchors[`node${i + 1}`] = [pn.at[0], pn.icon.y + pn.icon.h * 0.4];
    });
    placed.forEach((pn) => {
      const key = anchorKey(pn.nd.name);
      if (!(key in anchors)) anchors[key] = [pn.at[0], pn.icon.y + pn.icon.h * 0.4];
    });
    links.forEach((l, i) => {
      anchors[`link${i + 1}`] = bus ? [(placed[l.a].at[0] + placed[l.b].at[0]) / 2, bus[0][1]] : along(linkPts[i], 0.5).at;
    });
    const all = placed.flatMap((pn) => rectPts(pn.outer));
    if (bus) {
      anchors.bus = [(bus[0][0] + bus[1][0]) / 2, bus[0][1]];
      anchors.center = anchors.bus;
      all.push([bus[0][0] - 10, bus[0][1] - 12], [bus[1][0] + 10, bus[0][1] + 12]);
    } else {
      const xs = placed.map((pn) => pn.at[0]);
      const ys = placed.map((pn) => pn.at[1]);
      anchors.center = layout === "star" ? anchors.node1 : [(Math.min(...xs) + Math.max(...xs)) / 2, (Math.min(...ys) + Math.max(...ys)) / 2];
    }
    // An open picture: notes may sit in its gaps, clear of every icon, label and cable.
    const strokes: Pt[][] = [...placed.flatMap((pn) => solid(pn.icon)), ...linkPts.filter((l) => l.length > 1), ...drops, ...(bus ? [[bus[0], bus[1]]] : [])];
    const bounds = textRect(all.map(([x, y]) => ({ rect: { x, y, w: 0, h: 0 } } as TextBox)));
    const show = (i: number, p: number): number => clamp01((p - (i / Math.max(1, nodes.length)) * 0.5) / 0.25);
    return {
      bounds, texts, strokes, anchors,
      draw: (c, p, t) => {
        const wires = clamp01((p - 0.45) / 0.45);
        if (bus) {
          const [b0, b1] = bus;
          const mid = (b0[0] + b1[0]) / 2;
          const half = ((b1[0] - b0[0]) / 2) * wires;
          line(c, [[mid - half, b0[1]], [mid + half, b0[1]]], COLORS.ink, 5);
          if (wires >= 1) for (const x of [b0[0], b1[0]]) line(c, [[x, b0[1] - 13], [x, b0[1] + 13]], COLORS.ink, 6);
          for (const d of drops) line(c, partialLine(d, wires), COLORS.grey, 3);
        }
        links.forEach((l, i) => {
          if (bus) return;
          const pts = partialLine(linkPts[i], wires);
          if (l.wireless) dashed(c, pts, COLORS.purple, 3, [9, 7]);
          else line(c, pts, COLORS.grey, 3);
        });
        placed.forEach((pn, i) => {
          const k = show(i, p);
          if (k <= 0) return;
          drawDevice(c, pn.nd.type, pn.icon.x, pn.icon.y + (1 - k) * 8, pn.icon.h, k);
          drawLabel(c, pn.t, k);
        });
        // Packets: each route in turn, after the picture has drawn in.
        if (p >= 1 && trips.length) {
          const speed = 300;
          trips.forEach((pts, k) => {
            const len = pathLength(pts);
            const period = len / speed + 0.9;
            const local = (t - 1.4 + k * (period / trips.length)) % period;
            if (local < 0) return;
            const f = clamp01(local / (len / speed));
            if (f >= 1) return;
            const { at } = along(pts, f);
            envelope(c, at, accent);
          });
        }
      },
    };
  }, "full", true, loops);
}

const partialLine = (pts: Pt[], k: number): Pt[] => (k >= 1 ? pts : k <= 0 || pts.length < 2 ? [] : [pts[0], [pts[0][0] + (pts[1][0] - pts[0][0]) * k, pts[0][1] + (pts[1][1] - pts[0][1]) * k]]);

/** A small envelope: the packet. */
function envelope(c: CanvasRenderingContext2D, at: Pt, color: string): void {
  const [w, h] = [30, 20];
  const [x, y] = [at[0] - w / 2, at[1] - h / 2];
  c.beginPath();
  c.roundRect(x, y, w, h, 3);
  c.fillStyle = tint(color, 0.35);
  c.fill();
  c.strokeStyle = COLORS.ink;
  c.lineWidth = 2;
  c.stroke();
  line(c, [[x + 2, y + 2], [at[0], at[1] + 2], [x + w - 2, y + 2]], COLORS.ink, 2);
}

export const asset: Asset2d = {
  card,
  build: network,
  gallery: [
    "const n = kit.network({nodes: ['Internet', 'Router', 'Wi-Fi', 'Laptop', 'Phone', 'Desktop', 'Firewall'], links: [['Internet', 'Firewall'], ['Firewall', 'Router'], ['Router', 'Wi-Fi'], ['Router', 'Desktop'], ['Wi-Fi', 'Laptop'], ['Wi-Fi', 'Phone']], packet: ['Phone', 'Internet']}); kit.title('A home network'); kit.leader('blocks unwanted traffic', n + '.Firewall'); kit.leader('radio, no cable', n + '.link5'); kit.leader('your ISP and beyond', n + '.Internet')",
    "kit.network({topology: 'bus', count: 6, packet: ['PC 1', 'Laptop']})",
    "kit.network({topology: 'ring', count: 8, packets: [['PC 1', 'PC 3'], ['PC 4', 'PC 6']]})",
    "kit.network({topology: 'mesh', count: 6, slot: 'left-half'}); kit.network({topology: 'star', count: 3, slot: 'right-half'})",
    "kit.network({topology: 'tree', packet: true})",
  ],
};
