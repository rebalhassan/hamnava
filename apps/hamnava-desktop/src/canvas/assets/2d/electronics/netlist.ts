// Reads the circuit a model describes into a checked netlist: one source, a series loop whose entries are parts or
// parallel groups of branches, and voltmeters across named parts. Every shape this accepts lays out cleanly, so
// anything else is refused here with an Error that says what to write instead.
import { hint } from "../../../nearest";

export const PART_TYPES = [
  "cell", "battery", "dc", "ac", "resistor", "variable-resistor", "lamp", "led", "diode", "switch", "button",
  "capacitor", "fuse", "ammeter", "voltmeter", "motor", "buzzer",
] as const;
export type PartType = typeof PART_TYPES[number];
export const SOURCE_TYPES: readonly PartType[] = ["cell", "battery", "dc", "ac"];

export interface Part {
  id: string;
  type: PartType;
  /** The value or name printed beside it ("330 Ω", "9 V"). */
  text?: string;
  /** Switches and push buttons: whether the contact is made. */
  closed: boolean;
  /** Diodes and LEDs: turned against the current, so they block it. */
  reverse: boolean;
  /** Batteries: how many cells the symbol shows. */
  cells: number;
}
export interface Group { id: string; branches: Part[][] }
export type Entry = { part: Part } | { group: Group };
/** A voltmeter across one part, or across a whole parallel group (`group` set). */
export interface Meter { id: string; text?: string; part?: string; group?: string }
export type Style = "iec" | "us";
export type Flow = "none" | "conventional" | "electron";

export interface Netlist {
  source: Part;
  /** The loop after the source, in the direction conventional current takes from its + terminal. */
  loop: Entry[];
  meters: Meter[];
  style: Style;
  flow: Flow;
  /** A ground symbol on the source's negative terminal. */
  ground: boolean;
}

export const LIMITS = { loop: 8, parts: 14, groups: 2, branches: [2, 4], branchParts: 3, meters: 3, text: 14 } as const;

const USAGE = "circuit takes {parts: ['battery', 'switch', {type: 'resistor', value: '330 Ω'}, 'led']}";
const PREFIX: Record<PartType, string> = {
  cell: "cell", battery: "battery", dc: "supply", ac: "supply", resistor: "r", "variable-resistor": "vr", lamp: "lamp",
  led: "led", diode: "d", switch: "sw", button: "button", capacitor: "c", fuse: "fuse", ammeter: "a", voltmeter: "v",
  motor: "motor", buzzer: "buzzer",
};
/** Words models use for each part, squashed to lowercase letters and digits. */
const WORDS: Record<string, PartType | "ground" | "closed-switch"> = {
  cell: "cell", battery: "battery", dc: "dc", dcsupply: "dc", dcsource: "dc", powersupply: "dc", supply: "dc", psu: "dc",
  voltagesource: "dc", dcpowersupply: "dc", ac: "ac", acsupply: "ac", acsource: "ac", acpowersupply: "ac", mains: "ac",
  resistor: "resistor", fixedresistor: "resistor", res: "resistor", variableresistor: "variable-resistor",
  rheostat: "variable-resistor", potentiometer: "variable-resistor", pot: "variable-resistor", lamp: "lamp", bulb: "lamp",
  lightbulb: "lamp", light: "lamp", filamentlamp: "lamp", led: "led", lightemittingdiode: "led", diode: "diode",
  switch: "switch", openswitch: "switch", toggleswitch: "switch", closedswitch: "closed-switch", button: "button",
  pushbutton: "button", pushswitch: "button", pushtomake: "button", capacitor: "capacitor", cap: "capacitor",
  fuse: "fuse", ammeter: "ammeter", voltmeter: "voltmeter", motor: "motor", buzzer: "buzzer", bell: "buzzer",
  ground: "ground", earth: "ground", gnd: "ground",
};
const RESERVED = ["positive", "negative", "source", "ground"];

function typeOf(raw: unknown): PartType | "ground" | "closed-switch" {
  if (typeof raw !== "string" || !raw.trim()) throw new Error(`each part is a name like 'lamp' or {type: 'resistor', value: '330 Ω'}; parts: ${PART_TYPES.join(", ")}`);
  const key = raw.toLowerCase().replace(/[^a-z0-9]/g, "");
  const found = WORDS[key] ?? WORDS[key.replace(/e?s$/, "")];
  if (found) return found;
  throw new Error(`unknown part "${raw}": ${hint(raw, [...PART_TYPES, "ground"])}parts: ${PART_TYPES.join(", ")}`);
}

/** "330 Ω" for a resistor's 330, "4.7 kΩ" for 4700, "9 V" for a battery's 9. */
export function formatValue(type: PartType, v: number): string {
  const unit = type === "resistor" || type === "variable-resistor" ? "Ω"
    : SOURCE_TYPES.includes(type) || type === "voltmeter" ? "V" : type === "ammeter" || type === "fuse" ? "A" : "";
  const num = (n: number): string => String(Number(n.toPrecision(3)));
  if (unit === "Ω" && Math.abs(v) >= 1e6) return `${num(v / 1e6)} MΩ`;
  if (unit === "Ω" && Math.abs(v) >= 1e3) return `${num(v / 1e3)} kΩ`;
  return unit ? `${num(v)} ${unit}` : num(v);
}

function textOf(type: PartType, o: Record<string, unknown>): string | undefined {
  const raw = [o.value, o.label, o.text, o.ohms, o.volts, o.reading, o.rating].find((v) => v !== undefined && v !== null && v !== "");
  if (raw === undefined) return undefined;
  const text = typeof raw === "number" && Number.isFinite(raw) ? formatValue(type, raw) : String(raw).trim();
  if (text.length > LIMITS.text) throw new Error(`"${text}" is too long for a ${type}'s value: keep it short, like '330 Ω' or '9 V'`);
  return text || undefined;
}

interface Raw { kind: "part"; part: Part; across?: string }
type RawEntry = Raw | { kind: "group"; group: Group; raw: Raw[][] } | { kind: "ground" };

/** The checked netlist for `o`: an options object with `parts`, or the parts list alone. */
export function parseNetlist(o: unknown): Netlist {
  if (o === undefined || o === null || typeof o !== "object") throw new Error(USAGE);
  const opts = (Array.isArray(o) ? { parts: o } : o) as Record<string, unknown>;
  const list = [opts.parts, opts.components, opts.loop, opts.series, opts.items].find(Array.isArray) as unknown[] | undefined;
  if (!list) throw new Error(USAGE);
  if (list.length === 0) throw new Error(`the circuit is empty: ${USAGE}`);

  const counts = new Map<string, number>();
  const used = new Set<string>();
  const nextId = (type: PartType): string => {
    const prefix = PREFIX[type];
    if (SOURCE_TYPES.includes(type) && !used.has(prefix)) return prefix;
    let n = counts.get(prefix) ?? 0;
    let id: string;
    do { n += 1; id = `${prefix}${n}`; } while (used.has(id));
    counts.set(prefix, n);
    return id;
  };
  const claim = (asked: unknown, type: PartType | "group"): string => {
    let id: string;
    if (asked === undefined || asked === null || asked === "") {
      if (type === "group") { let n = 0; do { n += 1; id = `p${n}`; } while (used.has(id)); } else id = nextId(type);
    } else {
      id = String(asked).trim();
      if (!/^[A-Za-z][A-Za-z0-9_-]{0,19}$/.test(id)) throw new Error(`part id "${id}" must be a short name of letters and digits, like 'r1' or 'bulb'`);
      if (RESERVED.includes(id)) throw new Error(`"${id}" is a terminal's anchor name: give the part another id`);
    }
    if ([...used].some((u) => u.toLowerCase() === id.toLowerCase())) throw new Error(`two parts are both called "${id}": give each part its own id`);
    used.add(id);
    return id;
  };

  const part = (v: unknown, where: string): Raw | { kind: "ground" } => {
    const obj = v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
    const rawType = obj ? [obj.type, obj.kind, obj.part, obj.component, obj.symbol].find((s) => typeof s === "string") ?? (obj.across !== undefined ? "voltmeter" : undefined) : v;
    if (obj && rawType === undefined) throw new Error(`each ${where} is a name like 'lamp' or an object with a type: {type: 'resistor', value: '330 Ω'}`);
    let type = typeOf(rawType);
    if (type === "ground") return { kind: "ground" };
    let closed = obj?.closed === true || obj?.on === true || obj?.pressed === true || obj?.state === "closed";
    if (type === "closed-switch") { type = "switch"; closed = obj?.closed !== false; }
    const reverse = obj?.reverse === true || obj?.reversed === true || obj?.backwards === true;
    const cellsRaw = Number(obj?.cells ?? 2);
    const cells = type === "battery" ? Math.min(4, Math.max(2, Number.isFinite(cellsRaw) ? Math.round(cellsRaw) : 2)) : 1;
    const across = obj?.across === undefined ? undefined : String(obj.across);
    const p: Part = { id: claim(obj?.id, type), type, text: obj ? textOf(type, obj) : undefined, closed, reverse, cells };
    return { kind: "part", part: p, across };
  };

  const entries: RawEntry[] = [];
  const meters: Raw[] = [];
  for (const v of list) {
    const obj = v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
    const par = obj ? (obj.parallel ?? obj.branches) : Array.isArray(v) ? v : undefined;
    if (par !== undefined) {
      if (!Array.isArray(par) || par.length < LIMITS.branches[0] || par.length > LIMITS.branches[1]) {
        throw new Error(`a parallel group has ${LIMITS.branches[0]} to ${LIMITS.branches[1]} branches: {parallel: [['lamp'], ['lamp']]}, each branch a list of parts`);
      }
      const raw: Raw[][] = par.map((b) => {
        const parts = Array.isArray(b) ? b : [b];
        if (parts.length === 0) throw new Error("a parallel branch needs at least one part: {parallel: [['lamp'], ['resistor', 'led']]}");
        if (parts.length > LIMITS.branchParts) throw new Error(`a parallel branch takes at most ${LIMITS.branchParts} parts`);
        return parts.map((x) => {
          if (x && typeof x === "object" && !Array.isArray(x) && ((x as Record<string, unknown>).parallel !== undefined || (x as Record<string, unknown>).branches !== undefined)) {
            throw new Error("parallel groups cannot sit inside a branch: list the groups one after another in parts");
          }
          if (Array.isArray(x)) throw new Error("parallel groups cannot sit inside a branch: list the groups one after another in parts");
          const r = part(x, "branch part");
          if (r.kind === "ground") throw new Error("ground goes on the source's negative terminal: pass ground: true");
          if (r.across !== undefined) throw new Error(`a voltmeter with across goes in parts, not in a branch: {type: 'voltmeter', across: '${r.across}'}`);
          if (SOURCE_TYPES.includes(r.part.type)) throw new Error("the source goes in the main loop, not in a parallel branch: one source per circuit");
          return r;
        });
      });
      const id = claim(obj?.id, "group");
      entries.push({ kind: "group", group: { id, branches: raw.map((b) => b.map((r) => r.part)) }, raw });
      continue;
    }
    const r = part(v, "part");
    if (r.kind === "ground") { entries.push(r); continue; }
    if (r.part.type === "voltmeter") {
      if (r.across === undefined) throw new Error("a voltmeter goes across a part, not in the loop: {type: 'voltmeter', across: 'r1'} (an ammeter goes in the loop)");
      meters.push(r);
      continue;
    }
    if (r.across !== undefined) throw new Error(`only a voltmeter takes across; a ${r.part.type} goes in the loop`);
    entries.push(r);
  }
  for (const v of Array.isArray(opts.meters) ? opts.meters : []) {
    const r = part(v && typeof v === "object" ? { type: "voltmeter", ...(v as object) } : v, "meter");
    if (r.kind === "ground" || r.part.type !== "voltmeter" || r.across === undefined) throw new Error("meters lists voltmeters: [{type: 'voltmeter', across: 'r1'}]; put an ammeter in the loop");
    meters.push(r);
  }

  // The one source, and the loop read from its + terminal round to its - terminal.
  const sources = entries.flatMap((e, i) => (e.kind === "part" && SOURCE_TYPES.includes(e.part.type) ? [i] : []));
  if (sources.length === 0) throw new Error(`a circuit needs a source in parts: add 'battery' (or 'cell', 'dc', 'ac'). ${USAGE}`);
  if (sources.length > 1) throw new Error("a circuit takes one source: for more cells use {type: 'battery', cells: 3}");
  const at = sources[0];
  const source = (entries[at] as Raw).part;
  const loopRaw = [...entries.slice(at + 1), ...entries.slice(0, at)];
  let ground = opts.ground === true;
  const grounds = loopRaw.flatMap((e, i) => (e.kind === "ground" ? [i] : []));
  if (grounds.length > 0) {
    if (grounds.length > 1 || grounds[0] !== loopRaw.length - 1) throw new Error("ground goes on the source's negative terminal: put 'ground' last in parts, or pass ground: true");
    ground = true;
  }
  const loop: Entry[] = loopRaw.flatMap((e): Entry[] => (e.kind === "part" ? [{ part: e.part }] : e.kind === "group" ? [{ group: e.group }] : []));
  if (loop.length === 0) throw new Error("the source needs something to power: add a part after it, like ['battery', 'lamp']");
  if (loop.length > LIMITS.loop) throw new Error(`a circuit takes at most ${LIMITS.loop} parts or groups in its loop: group some in parallel or draw two circuits`);
  const groups = loop.flatMap((e) => ("group" in e ? [e.group] : []));
  if (groups.length > LIMITS.groups) throw new Error(`a circuit takes at most ${LIMITS.groups} parallel groups`);
  const all = [source, ...loop.flatMap((e) => ("part" in e ? [e.part] : e.group.branches.flat()))];
  if (all.length > LIMITS.parts) throw new Error(`a circuit takes at most ${LIMITS.parts} parts: draw fewer, or two circuits`);

  // A voltmeter alone in a branch is a voltmeter across the group; an ammeter alone in one would short it out.
  const meterList: Meter[] = [];
  for (const g of groups) {
    for (const b of g.branches) {
      if (b.length === 1 && b[0].type === "ammeter") throw new Error(`an ammeter alone in a parallel branch shorts out ${g.id}: put the ammeter in series, in the loop or inside a branch with another part`);
      if (b.some((p) => p.type === "voltmeter") && b.length > 1) throw new Error("a voltmeter in a branch must be alone there; or put {type: 'voltmeter', across: 'lamp1'} in parts");
    }
    const vs = g.branches.filter((b) => b[0].type === "voltmeter").map((b) => b[0]);
    if (vs.length > 0) {
      g.branches = g.branches.filter((b) => b[0].type !== "voltmeter");
      if (g.branches.length === 0) throw new Error(`parallel group ${g.id} has only voltmeters in it: give it a branch with a part`);
      if (vs.length > 1) throw new Error(`two voltmeters across ${g.id}: one is enough`);
      meterList.push({ id: vs[0].id, text: vs[0].text, group: g.id });
    }
  }
  // A group left with one branch is that branch in series.
  const flat: Entry[] = loop.flatMap((e): Entry[] => ("group" in e && e.group.branches.length === 1 ? e.group.branches[0].map((p) => ({ part: p })) : [e]));
  for (const m of meterList) {
    const g = flat.find((e) => "group" in e && e.group.id === m.group);
    if (!g) {
      const branch = loop.flatMap((e) => ("group" in e && e.group.id === m.group ? e.group.branches : []))[0];
      if (branch.length !== 1) throw new Error(`a voltmeter across a branch of several parts cannot be drawn: put {type: 'voltmeter', across: '${branch[0].id}'} for one part`);
      m.part = branch[0].id;
      m.group = undefined;
    }
  }

  // Each voltmeter across names a part, the source or a group.
  const ids = all.map((p) => p.id);
  const groupIds = flat.flatMap((e) => ("group" in e ? [e.group.id] : []));
  for (const r of meters) {
    let target = String(r.across).trim();
    if (["source", "battery", "cell", "supply", "positive", "negative"].includes(target.toLowerCase()) && !ids.includes(target)) target = source.id;
    if (!ids.includes(target) && !groupIds.includes(target)) {
      // across: 'lamp' with one lamp on the board means that lamp
      const word = WORDS[target.toLowerCase().replace(/[^a-z0-9]/g, "")];
      const same = all.filter((p) => p.type === word);
      if (same.length === 1) target = same[0].id;
      else throw new Error(`voltmeter across "${r.across}": no such part. ${hint(target, [...ids, ...groupIds])}parts: ${[...ids, ...groupIds].join(", ")}`);
    }
    if (groupIds.includes(target)) { meterList.push({ id: r.part.id, text: r.part.text, group: target }); continue; }
    // Across a part in an inner branch: across the whole group when the part is alone in its branch.
    const home = flat.find((e) => "group" in e && e.group.branches.some((b, i) => i > 0 && b.some((p) => p.id === target)));
    if (home && "group" in home) {
      const branch = home.group.branches.find((b) => b.some((p) => p.id === target)) as Part[];
      if (branch.length > 1) throw new Error(`voltmeter across ${target} cannot be drawn cleanly inside a branch with other parts: move ${target} to the first branch, or measure across the group (across: '${home.group.id}')`);
      meterList.push({ id: r.part.id, text: r.part.text, group: home.group.id });
      continue;
    }
    meterList.push({ id: r.part.id, text: r.part.text, part: target });
  }
  if (meterList.length > LIMITS.meters) throw new Error(`a circuit takes at most ${LIMITS.meters} voltmeters`);
  const seen = new Set<string>();
  for (const m of meterList) {
    const key = m.part ?? `group:${m.group}`;
    if (seen.has(key)) throw new Error(`two voltmeters across ${m.part ?? m.group}: one is enough`);
    seen.add(key);
  }

  const styleRaw = String(opts.style ?? opts.resistor ?? opts.symbols ?? "iec").toLowerCase();
  const style: Style = ["us", "ansi", "zigzag", "american"].includes(styleRaw) ? "us" : "iec";
  const f = opts.flow ?? opts.current ?? opts.animate;
  const fs = typeof f === "string" ? f.toLowerCase() : "";
  const flow: Flow = f === true || ["conventional", "current", "on", "true"].includes(fs) ? "conventional" : fs.startsWith("electron") ? "electron" : "none";
  return { source, loop: flat, meters: meterList, style, flow, ground };
}

/** Whether this part stops a steady current: an open switch, a diode the wrong way round, a voltmeter, or a
 *  capacitor on a DC source (it passes alternating current). */
export function blocks(p: Part, ac: boolean): boolean {
  if (p.type === "switch" || p.type === "button") return !p.closed;
  if (p.type === "diode" || p.type === "led") return p.reverse;
  if (p.type === "voltmeter") return true;
  if (p.type === "capacitor") return !ac;
  return false;
}

/** Which parts carry current: none when the loop is broken, and none in a blocked branch. */
export function conducting(n: Netlist): Set<string> {
  const ac = n.source.type === "ac";
  const open = n.loop.some((e) => ("part" in e ? blocks(e.part, ac) : e.group.branches.every((b) => b.some((p) => blocks(p, ac)))));
  const on = new Set<string>();
  if (open) return on;
  on.add(n.source.id);
  for (const e of n.loop) {
    if ("part" in e) on.add(e.part.id);
    else for (const b of e.group.branches) if (!b.some((p) => blocks(p, ac))) for (const p of b) on.add(p.id);
  }
  return on;
}
