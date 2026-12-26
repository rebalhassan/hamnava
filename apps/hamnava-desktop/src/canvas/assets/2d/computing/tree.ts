// A tree drawn from nested data: a binary search tree built by inserting keys in order, any binary tree
// ({key, left, right}), or a general tree (a file system, an org chart) top-down or as an indented outline.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import { type Kit, type Pt, type Rect, type TextBox, COLORS, PAPER, drawLabel, line, tint, paint, clamp01 } from "../../../kit";
import {
  anchorKey, choice, fitLines, isObj, onlyKeys, options, place, roundBox, solid, text, textRect,
} from "./common";

export const card: AssetCard = {
  id: "tree",
  call: "kit.tree",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A tree from data: a binary search tree from keys inserted in order, any binary tree, or a folder/org-chart tree.",
  aliases: ["binary tree", "binary search tree", "bst", "tree data structure", "file system tree", "folder tree", "directory tree", "org chart", "hierarchy", "family tree", "search tree"],
  answers: [
    "how does a binary search tree find a number so fast",
    "what does my computer's folder structure look like",
    "why does inserting sorted numbers make a tree lopsided",
    "how are files organised in folders",
  ],
  anchors: [
    { name: "root", note: "the top node" },
    { name: "node1", note: "nodes by number, top to bottom and left to right; each node also answers to its own key or name ('50', 'docs')" },
    { name: "node2", note: "the second node" },
    { name: "found", note: "with search: the node the search ends on" },
  ],
  params: [
    { name: "keys", note: "a list of numbers or words inserted in order into a binary search tree: [50, 30, 70, 20]" },
    { name: "root", note: "nested data instead: {name, children: [...]} for any tree, or {key, left, right} for a binary tree; a string is a leaf" },
    { name: "search", note: "a key to look up in the BST: lights the path from the root" },
    { name: "path", note: "names or keys to light up, root first, for any tree" },
    { name: "layout", note: "'down' (default) or 'indent' (a folder outline, as a file explorer shows it)" },
    { name: "keys count", note: "at most 31 keys and 8 levels", range: [1, 31] },
  ],
  facts: "BST rule: smaller keys go left, larger go right, duplicates are ignored; in-order position sets each node's x, so left and right never swap. A search visits one node per level.",
  example: "const t = kit.tree({keys: [50, 30, 70, 20, 40, 60, 80], search: 60}); kit.leader('60 > 50, so go right', t + '.70')",
};

interface TNode { label: string; kids: (TNode | null)[]; binary: boolean }
const MAX_NODES = 40;
const MAX_LEVELS = 8;
const USAGE = "kit.tree({keys: [50, 30, 70]}) or kit.tree({root: {name: 'C:', children: ['Users', {name: 'Windows', children: ['System32']}]}})";

/** Inserts `keys` in order into a binary search tree (duplicates skipped). Numbers compare as numbers. */
export function bst(keys: (string | number)[]): TNode | null {
  const numeric = keys.every((k) => typeof k === "number" || (typeof k === "string" && k.trim() !== "" && Number.isFinite(Number(k))));
  const cmp = (a: string, b: string): number => (numeric ? Number(a) - Number(b) : a.localeCompare(b));
  let root: TNode | null = null;
  for (const raw of keys) {
    const k = String(raw).trim();
    const node: TNode = { label: k, kids: [null, null], binary: true };
    if (!root) { root = node; continue; }
    let at: TNode = root;
    for (;;) {
      const d = cmp(k, at.label);
      if (d === 0) break;
      const side = d < 0 ? 0 : 1;
      const next = at.kids[side];
      if (!next) { at.kids[side] = node; break; }
      at = next;
    }
  }
  return root;
}

/** The nodes visited searching a BST for `key`, root first. */
export function bstSearch(root: TNode | null, key: string): { path: TNode[]; found: boolean } {
  const numeric = (s: string): boolean => s.trim() !== "" && Number.isFinite(Number(s));
  const path: TNode[] = [];
  let at = root;
  while (at) {
    path.push(at);
    const d = numeric(key) && numeric(at.label) ? Number(key) - Number(at.label) : key.localeCompare(at.label);
    if (d === 0) return { path, found: true };
    at = at.kids[d < 0 ? 0 : 1];
  }
  return { path, found: false };
}

/** Reads nested data: a string leaf, {name, children}, or {key, left, right}. */
function parse(v: unknown, count: { n: number }, depth: number): TNode {
  if (++count.n > MAX_NODES) throw new Error(`a tree may have at most ${MAX_NODES} nodes: show part of it`);
  if (depth > MAX_LEVELS) throw new Error(`a tree may be at most ${MAX_LEVELS} levels deep`);
  const leaf = text(v);
  if (leaf !== undefined) return { label: leaf, kids: [], binary: false };
  if (!isObj(v)) throw new Error(`each tree node is a name or {name, children: [...]} (or {key, left, right}): ${USAGE}`);
  const label = text(v.name ?? v.label ?? v.key ?? v.value ?? v.id ?? v.title);
  if (label === undefined) throw new Error("each tree node needs a name (or key): {name: 'docs', children: [...]}");
  if ("left" in v || "right" in v) {
    const side = (s: unknown): TNode | null => (s === undefined || s === null ? null : parse(s, count, depth + 1));
    const kids = [side(v.left), side(v.right)];
    for (const k of kids) if (k) k.binary = true;
    return { label, kids, binary: true };
  }
  const list = v.children ?? v.kids ?? v.items ?? v.nodes;
  if (list !== undefined && !Array.isArray(list)) throw new Error("children must be a list: {name: 'docs', children: ['a.txt', 'b.txt']}");
  return { label, kids: (list ?? []).map((k) => parse(k, count, depth + 1)), binary: false };
}

interface Placed {
  node: TNode; x: number; depth: number; parent: Placed | null; index: number;
}

/** Positions in grid units: x by in-order rank (binary) or leaf order with parents centred (general). */
export function arrange(root: TNode): { list: Placed[]; cols: number; levels: number } {
  const list: Placed[] = [];
  let next = 0;
  const visit = (n: TNode, depth: number, parent: Placed | null): Placed => {
    const me: Placed = { node: n, x: 0, depth, parent, index: 0 };
    list.push(me);
    if (n.binary) {
      const [l, r] = n.kids;
      if (l) visit(l, depth + 1, me);
      me.x = next++;
      if (r) visit(r, depth + 1, me);
    } else {
      const kids = n.kids.filter((k): k is TNode => k !== null).map((k) => visit(k, depth + 1, me));
      if (kids.length === 0) me.x = next++;
      else me.x = (kids[0].x + kids[kids.length - 1].x) / 2;
    }
    return me;
  };
  visit(root, 0, null);
  // Number nodes top to bottom, left to right.
  const order = [...list].sort((a, b) => a.depth - b.depth || a.x - b.x);
  order.forEach((p, i) => { p.index = i + 1; });
  return { list: order, cols: Math.max(1, next), levels: Math.max(...list.map((p) => p.depth)) + 1 };
}

interface Drawn { p: Placed; box: Rect; round: boolean; texts: TextBox[]; at: Pt; folder: boolean }

export function tree(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  const a = options(o, more, USAGE);
  onlyKeys(a, ["keys", "root", "data", "tree", "search", "path", "layout", "kind"], "tree");
  let root: TNode | null;
  const keyList = a.keys;
  if (keyList !== undefined) {
    if (!Array.isArray(keyList) || keyList.length === 0) throw new Error("keys must be a list of numbers or words to insert in order: {keys: [50, 30, 70]}");
    if (keyList.length > 31) throw new Error("at most 31 keys fit: use fewer");
    const ks = keyList.map((k) => {
      const s = text(k);
      if (s === undefined) throw new Error("each key is a number or a short word: {keys: [50, 30, 70]}");
      return s;
    });
    root = bst(ks);
  } else {
    const data = a.root ?? a.data ?? a.tree;
    if (data === undefined) throw new Error(`tree needs keys (to build a binary search tree) or root (nested data): ${USAGE}`);
    root = parse(data, { n: 0 }, 1);
  }
  if (!root) throw new Error("the tree is empty: give it at least one key");
  const { list, cols, levels } = arrange(root);
  if (levels > MAX_LEVELS) {
    throw new Error(`these keys make a tree ${levels} levels deep (sorted input makes a chain); at most ${MAX_LEVELS} fit: shuffle or shorten the keys`);
  }
  const layout = choice(a.layout, ["down", "indent"] as const, "down", "layout");
  if (layout === "indent" && root.binary) throw new Error("layout 'indent' is for folder-like trees; draw a binary tree with layout 'down'");

  // What to light up.
  let lit: TNode[] = [];
  let found: TNode | null = null;
  if (a.search !== undefined) {
    const key = text(a.search);
    if (key === undefined) throw new Error("search takes one key to look up: {keys: [...], search: 40}");
    if (!root.binary) throw new Error("search follows the BST rule, so it needs a binary tree: give keys, or use path for other trees");
    const s = bstSearch(root, key);
    lit = s.path;
    found = s.found ? s.path[s.path.length - 1] : null;
  } else if (a.path !== undefined) {
    if (!Array.isArray(a.path)) throw new Error("path is a list of node names or keys, root first: path: ['C:', 'Users', 'me']");
    lit = a.path.map((v) => {
      const s = text(v);
      const hit = list.find((p) => p.node.label === s) ?? list.find((p) => p.node.label.toLowerCase() === (s ?? "").toLowerCase());
      if (!hit) throw new Error(`path names "${String(v)}", which is not in the tree: names are ${list.map((p) => p.node.label).slice(0, 12).join(", ")}`);
      return hit.node;
    });
  }
  const accent = paint(typeof a.color === "string" ? a.color : undefined, "copper");
  const binary = root.binary;

  return kit.add("tree", [a], place(a), 1.2 + Math.min(1.2, lit.length * 0.25), (r) => {
    const drawn: Drawn[] = layout === "indent" ? indent(kit, list, r) : down(kit, list, cols, levels, r, binary);
    const by = new Map(drawn.map((d) => [d.p, d]));
    const litSet = new Set(lit);
    const edges = drawn.filter((d) => d.p.parent).map((d) => {
      const parent = by.get(d.p.parent as Placed) as Drawn;
      return { from: parent, to: d, pts: layout === "indent" ? indentEdge(parent, d) : binary ? straight(parent, d) : elbow(parent, d), lit: litSet.has(d.p.node) && litSet.has(parent.p.node) };
    });
    const texts = drawn.flatMap((d) => d.texts);
    // A leader lands just inside the top of a node, clear of its name.
    const pin = (d: Drawn): Pt => (layout === "indent" ? d.at : [d.at[0], d.box.y + Math.min(9, d.box.h * 0.2)]);
    const rootD = drawn.find((d) => d.p.depth === 0);
    const anchors: Record<string, Pt> = { root: rootD ? pin(rootD) : [r.x, r.y] };
    for (const d of drawn) {
      anchors[`node${d.p.index}`] = pin(d);
      const key = anchorKey(d.p.node.label);
      if (!(key in anchors)) anchors[key] = pin(d);
    }
    const foundAt = found ? drawn.find((d) => d.p.node === found) : undefined;
    if (foundAt) anchors.found = pin(foundAt);
    if (lit.length > 0) {
      const last = drawn.find((d) => d.p.node === lit[lit.length - 1]);
      if (last) anchors.end = pin(last);
    }
    const strokes: Pt[][] = [...drawn.flatMap((d) => solid(d.box)), ...edges.map((e) => e.pts)];
    const bounds = textRect([...texts, ...drawn.map((d) => ({ rect: d.box } as TextBox))]);
    const order = [...drawn].sort((x, y) => x.p.index - y.p.index);
    const appear = (d: Drawn): number => (order.indexOf(d) / Math.max(1, order.length)) * (lit.length ? 0.55 : 0.85);
    const litAt = (n: TNode): number => (lit.length ? 0.6 + (lit.indexOf(n) / lit.length) * 0.4 : 2);
    return {
      bounds, texts, strokes, anchors,
      draw: (c, p) => {
        for (const e of edges) {
          const k = clamp01((p - appear(e.from)) / 0.12);
          if (k <= 0) continue;
          const on = e.lit && p >= litAt(e.to.p.node);
          line(c, partialPts(e.pts, k), on ? accent : COLORS.grey, on ? 4.5 : 2.5);
        }
        for (const d of drawn) {
          const k = clamp01((p - appear(d)) / 0.1);
          if (k <= 0) continue;
          const on = litSet.has(d.p.node) && p >= litAt(d.p.node);
          const isFound = d.p.node === found && on;
          c.globalAlpha = k;
          if (d.folder || layout === "indent") drawIcon(c, d, on ? accent : COLORS.gold);
          else {
            const fill = isFound ? accent : on ? tint(accent, 0.72) : d.round ? tint(COLORS.teal, 0.82) : COLORS.box;
            roundBox(c, d.box, d.round ? d.box.h / 2 : 10, fill, on ? accent : d.round ? COLORS.teal : COLORS.ink, on ? 3.5 : 2.5);
          }
          for (const t of d.texts) drawLabel(c, isFound ? { ...t, color: PAPER } : t, k);
          c.globalAlpha = 1;
        }
      },
    };
  }, "full");
}

const partialPts = (pts: Pt[], k: number): Pt[] => {
  if (k >= 1) return pts;
  const seg = pts.slice(1).map((b, i) => Math.hypot(b[0] - pts[i][0], b[1] - pts[i][1]));
  let left = seg.reduce((s, v) => s + v, 0) * k;
  const out: Pt[] = [pts[0]];
  for (let i = 0; i < seg.length; i++) {
    if (left >= seg[i]) { out.push(pts[i + 1]); left -= seg[i]; continue; }
    const f = seg[i] ? left / seg[i] : 0;
    out.push([pts[i][0] + (pts[i + 1][0] - pts[i][0]) * f, pts[i][1] + (pts[i + 1][1] - pts[i][1]) * f]);
    break;
  }
  return out;
};

/** Top-down layout: one column per in-order rank (binary) or leaf (general), one row per level. */
function down(kit: Kit, list: Placed[], cols: number, levels: number, r: Rect, binary: boolean): Drawn[] {
  const idealCol = binary ? 86 : 190;
  const w = Math.min(r.w, cols * idealCol);
  const h = Math.min(r.h, levels * (binary ? 104 : 120));
  const colW = w / cols;
  const rowH = h / levels;
  if (colW < 34) throw new Error(`${cols} ${binary ? "nodes" : "leaves"} side by side do not fit this slot: use a wider slot or fewer nodes`);
  const x0 = r.x + (r.w - w) / 2;
  const y0 = r.y + (r.h - h) / 2;
  const nodeH = Math.max(28, Math.min(binary ? 60 : 64, rowH * 0.56, binary ? colW * 0.86 : 64));
  return list.map((p) => {
    const cx = x0 + (p.x + 0.5) * colW;
    const cy = y0 + (p.depth + 0.5) * rowH;
    const size = Math.max(16, Math.min(binary ? 26 : 24, nodeH * 0.48));
    const maxW = binary ? Math.max(nodeH, colW * 0.92) - 10 : colW * 0.9 - 20;
    const texts = fitLines(kit, p.node.label, cx, cy, maxW, nodeH - 6, { size, weight: binary ? 700 : 600, maxLines: binary ? 1 : 2, on: binary ? tint(COLORS.teal, 0.82) : COLORS.box });
    const tw = Math.max(...texts.map((t) => t.rect.w));
    const bw = binary ? Math.max(nodeH, tw + 18) : Math.min(colW * 0.9, Math.max(tw + 28, nodeH * 1.6));
    const box: Rect = { x: cx - bw / 2, y: cy - nodeH / 2, w: bw, h: nodeH };
    return { p, box, round: binary, texts, at: [cx, cy] as Pt, folder: false };
  });
}

/** Indented outline: one row per node in pre-order, children stepped right under their folder. */
function indent(kit: Kit, list: Placed[], r: Rect): Drawn[] {
  const pre: Placed[] = [];
  const kidsOf = new Map<Placed, Placed[]>();
  for (const p of list) if (p.parent) kidsOf.set(p.parent, [...(kidsOf.get(p.parent) ?? []), p]);
  for (const v of kidsOf.values()) v.sort((a, b) => a.x - b.x);
  const walk = (p: Placed): void => { pre.push(p); for (const k of kidsOf.get(p) ?? []) walk(k); };
  const top = list.find((p) => p.depth === 0);
  if (top) walk(top);
  const rowH = Math.min(58, r.h / pre.length);
  if (rowH < 24) throw new Error(`${pre.length} rows do not fit an outline in this slot: show fewer files or use layout 'down'`);
  const icon = rowH * 0.62;
  const step = Math.max(28, icon * 1.1);
  const size = Math.max(16, Math.min(28, rowH * 0.52));
  const rows = pre.map((p, i) => {
    const texts = [kit.text(kit.measure, p.node.label, 0, 0, { size, weight: p.node.kids.length ? 700 : 500, align: "left", max: r.w - p.depth * step - icon - 14 })];
    return { p, i, texts };
  });
  const w = Math.min(r.w, Math.max(...rows.map((row) => row.p.depth * step + icon + 14 + row.texts[0].rect.w)));
  const h = pre.length * rowH;
  const x0 = r.x + (r.w - w) / 2;
  const y0 = r.y + (r.h - h) / 2;
  return rows.map(({ p, i, texts }) => {
    const cy = y0 + (i + 0.5) * rowH;
    const ix = x0 + p.depth * step;
    const box: Rect = { x: ix, y: cy - icon / 2, w: icon, h: icon * 0.82 };
    box.y = cy - box.h / 2;
    for (const t of texts) { t.rect.x = ix + icon + 12; t.rect.y = cy - t.rect.h / 2; }
    const folder = p.node.kids.length > 0 || /\/$/.test(p.node.label);
    return { p, box, round: false, texts, at: [ix + icon / 2, cy] as Pt, folder };
  });
}

function straight(a: Drawn, b: Drawn): Pt[] {
  const [ax, ay] = a.at;
  const [bx, by] = b.at;
  const d = Math.hypot(bx - ax, by - ay) || 1;
  const ra = Math.min(a.box.h / 2, a.box.w / 2);
  const rb = Math.min(b.box.h / 2, b.box.w / 2);
  return [[ax + ((bx - ax) / d) * ra, ay + ((by - ay) / d) * ra], [bx - ((bx - ax) / d) * rb, by - ((by - ay) / d) * rb]];
}

function elbow(a: Drawn, b: Drawn): Pt[] {
  const y0 = a.box.y + a.box.h;
  const y1 = b.box.y;
  const mid = (y0 + y1) / 2;
  if (Math.abs(a.at[0] - b.at[0]) < 1) return [[a.at[0], y0], [b.at[0], y1]];
  return [[a.at[0], y0], [a.at[0], mid], [b.at[0], mid], [b.at[0], y1]];
}

function indentEdge(a: Drawn, b: Drawn): Pt[] {
  const x = a.box.x + a.box.w * 0.35;
  return [[x, a.box.y + a.box.h + 2], [x, b.at[1]], [b.box.x - 4, b.at[1]]];
}

/** A folder (a tab on a body) or a page with a folded corner, filled in `color`. */
function drawIcon(c: CanvasRenderingContext2D, d: Drawn, color: string): void {
  const { x, y, w, h } = d.box;
  if (d.folder) {
    c.beginPath();
    c.moveTo(x, y + h * 0.12);
    c.lineTo(x + w * 0.38, y + h * 0.12);
    c.lineTo(x + w * 0.48, y + h * 0.26);
    c.lineTo(x + w, y + h * 0.26);
    c.lineTo(x + w, y + h);
    c.lineTo(x, y + h);
    c.closePath();
    c.fillStyle = tint(color, 0.45);
    c.fill();
    c.strokeStyle = tint(color, -0.25);
    c.lineWidth = 2;
    c.stroke();
    return;
  }
  const pw = w * 0.74;
  const px = x + (w - pw) / 2;
  const f = pw * 0.32;
  c.beginPath();
  c.moveTo(px, y - h * 0.08);
  c.lineTo(px + pw - f, y - h * 0.08);
  c.lineTo(px + pw, y - h * 0.08 + f);
  c.lineTo(px + pw, y + h * 1.08);
  c.lineTo(px, y + h * 1.08);
  c.closePath();
  c.fillStyle = PAPER;
  c.fill();
  c.strokeStyle = COLORS.grey;
  c.lineWidth = 2;
  c.stroke();
  line(c, [[px + pw - f, y - h * 0.08], [px + pw - f, y - h * 0.08 + f], [px + pw, y - h * 0.08 + f]], COLORS.grey, 2);
}

export const asset: Asset2d = {
  card,
  build: tree,
  gallery: [
    "kit.tree({keys: [1, 2, 3, 4, 5, 6, 7, 8]}); kit.caption('Keys inserted in sorted order make a chain: no faster than a list')",
    "kit.tree({keys: [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15], search: 11, slot: 'left-half'}); kit.caption('A balanced tree finds any of 15 keys in 4 steps.')",
    "const t = kit.tree({root: {name: 'CEO', children: [{name: 'Engineering', children: ['Web team', 'Mobile team']}, {name: 'Sales', children: ['Europe', 'Americas']}, 'Finance']}}); kit.title('Who reports to whom'); kit.leader('runs the company', t + '.CEO'); kit.leader('two teams', t + '.Engineering'); kit.leader('no one below', t + '.Finance')",
    "const t = kit.tree({root: {name: 'C:', children: [{name: 'Users', children: [{name: 'sam', children: ['Documents', 'Pictures', 'notes.txt']}]}, {name: 'Windows', children: ['System32']}, 'pagefile.sys']}, layout: 'indent', path: ['C:', 'Users', 'sam', 'notes.txt'], slot: 'left-half'}); kit.leader('the full path is C:/Users/sam/notes.txt', t + '.notes_txt')",
    "kit.tree({root: {key: 'A', left: {key: 'B', right: 'D'}, right: {key: 'C', left: 'E', right: {key: 'F', left: 'G'}}}, path: ['A', 'C', 'F', 'G'], slot: 'center'})",
  ],
};
