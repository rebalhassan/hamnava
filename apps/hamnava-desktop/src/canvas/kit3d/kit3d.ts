// kit3d: the 3D twin of the 2D kit. Parts have ids and named anchors, materials come from presets,
// labels lay themselves out, and mechanisms move connected parts together. Geometry and materials
// are machine-skill's (vendor/lab-kit.js, MIT); this file is the part model the agent calls.
import * as THREE from "three";
import { hint, strict } from "../nearest";
import { CUT, GEO, LAB_PLANES, MAT, clamp, ease, heatGlow, setCaps, studioEnvironment } from "./vendor/lab-kit.js";
import { Sparks, plume } from "./fx";
import { PRESETS } from "./presets";
import type { MatOptions } from "./vendor/lab-kit.js";

// Cut faces: museum red on metal parts (a machine's sections read at a glance), and each other part's own colour
// so a planet's or an organ's layers stay told apart in a cutaway. Must run before any material is made.
setCaps("mixed");

export type Vec3 = [number, number, number];
export type Axis = "x" | "y" | "z";
/** A number, or the name of a param() slider whose live value is used. */
export type Live = number | string;
/** A material preset name ("steel"), preset options ({preset: "paint", color: "#c0392b"}), or a THREE material. */
export type MaterialSpec = string | (MatOptions & { preset?: string }) | THREE.Material;
/** "id", "id.anchor", or a point [x, y, z] in model metres. */
export type Ref = string | Vec3;

/** Options every part maker takes. */
export interface Place {
  id?: string;
  /** Position in the parent's frame, metres. */
  at?: Vec3;
  /** Rotation in degrees about x, y, z. */
  rotate?: Vec3;
  /** The id of the group or part this one is fixed to; it moves with it. */
  parent?: string;
  material?: MaterialSpec;
  color?: string;
  /** How far it moves out when exploded, metres in the parent's frame; default: outward from the centre. */
  explode?: Vec3;
  /** Casing that turns to glass in x-ray. */
  xray?: boolean;
  /** Extra named points in the part's own frame, metres. */
  anchors?: Record<string, Vec3>;
}

/** A part's state. Motions in assets/ may move it by writing base (position in the parent's frame) and rest (turn): kit3d re-applies both every frame. */
export interface Part {
  id: string;
  obj: THREE.Object3D;
  base: THREE.Vector3;
  explode: THREE.Vector3 | null;
  anchors: Record<string, THREE.Vector3>;
  xray: boolean;
  parent: string | null;
  axis: Axis;
  /** Angle about `axis` set by mechanisms (radians), and the rotation it is applied on top of. */
  angle: number;
  rest: THREE.Quaternion;
  rpm: number | null;
}

interface Label {
  id: string;
  text: string;
  value: (() => string) | null;
  shown: string;
  side: "left" | "right" | "above" | "below" | null;
  target: () => THREE.Vector3;
  sprite: THREE.Sprite;
  line: THREE.Line;
  width: number;
}

type Motion = (time: number, dt: number) => void;

export interface Kit3DHost {
  scene: THREE.Scene;
  camera: THREE.PerspectiveCamera;
  renderer: THREE.WebGLRenderer | null;
  params: () => Record<string, number>;
}

/** Built-in anchors every part has, from its current bounding box. */
const BOX_ANCHORS = ["center", "top", "bottom", "left", "right", "front", "back"] as const;
const AXES: Record<Axis, THREE.Vector3> = { x: new THREE.Vector3(1, 0, 0), y: new THREE.Vector3(0, 1, 0), z: new THREE.Vector3(0, 0, 1) };
/** Longest side of the model on screen, in scene units: the starting camera frames about this much. */
const FIT_SIZE = 4;
/** How long the model takes to reach a new fit after a part is added. */
const GLIDE_SECONDS = 0.5;
/** Space between the model and the studio floor, in scene units. */
const FLOOR_GAP = 0.12;
/** Where the fitted model sits: its scale and the position of its root. */
interface Fit { scale: number; position: THREE.Vector3 }
const LABEL_PX = 22;
const LABEL_GAP_PX = 70;
const DEG = Math.PI / 180;
const MAX_PARTS = 2000;

/** A short id that is the same for the same text: a call sent again replaces its part instead of doubling it. */
export function stableId(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  return (h >>> 0).toString(36);
}

/** `args` with an id derived from `name` and the options when the first argument is an options object without one. */
export function withStableId(name: string, args: unknown[]): unknown[] {
  const [first, ...rest] = args;
  if (first === null || typeof first !== "object" || Array.isArray(first) || "id" in first) return args;
  let text: string;
  try { text = JSON.stringify(first); } catch { return args; }
  return [{ ...first, id: `${name}-${stableId(text)}` }, ...rest];
}

const vec = (v: Vec3): THREE.Vector3 => new THREE.Vector3(v[0], v[1], v[2]);
const finite3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every((n) => Number.isFinite(n));

/** Turns a geometry built along +Y (or +Z for gears) so it runs along `axis`. */
function orient(geo: THREE.BufferGeometry, axis: Axis, from: Axis = "y"): THREE.BufferGeometry {
  if (axis === from) return geo;
  const q = new THREE.Quaternion().setFromUnitVectors(AXES[from], AXES[axis]);
  return geo.applyQuaternion(q);
}

/** A faint round floor that fades out at the rim, so the stage reads as a place with or without a model on it. */
function studioFloor(): THREE.Object3D {
  const group = new THREE.Group();
  group.name = "stage-floor";
  const disc = new THREE.CircleGeometry(6, 64).rotateX(-Math.PI / 2);
  // The first vertex is the centre: opaque there, clear at the rim.
  const fade = new Float32Array(disc.getAttribute("position").count * 4).fill(1);
  for (let i = 7; i < fade.length; i += 4) fade[i] = 0;
  disc.setAttribute("color", new THREE.BufferAttribute(fade, 4));
  const ground = new THREE.Mesh(disc, new THREE.MeshStandardMaterial({
    color: 0x2c3038, roughness: 0.9, vertexColors: true, transparent: true, opacity: 0.85, depthWrite: false,
  }));
  ground.receiveShadow = true;
  const rings = new THREE.PolarGridHelper(4.5, 12, 6, 96, 0x8a93a3, 0x59606c);
  rings.position.y = 0.005;
  Object.assign(rings.material, { transparent: true, opacity: 0.16, depthWrite: false });
  group.add(ground, rings);
  return group;
}

export class Kit3D {
  readonly root = new THREE.Group();
  private parts = new Map<string, Part>();
  private labels: Label[] = [];
  private motions: { id: string; kind: string; run: Motion }[] = [];
  private flows: { id: string; run: Motion; obj: THREE.Object3D }[] = [];
  private counter = 0;
  private studioReady = false;
  private fitted = 0;
  /** True once the first fit is applied; later fits glide. */
  private placed = false;
  private glide: { from: Fit; to: Fit; t: number } | null = null;
  /** The studio floor and the height it is moving to, just under the model. */
  private floor: { obj: THREE.Object3D; y: number } | null = null;
  autoFit = true;
  /** Mode amounts: current and wanted (0..1, or a param name). */
  private modes = { explode: { now: 0, want: 0 as Live }, xray: { now: 0, want: 0 as Live }, cut: { now: 0, want: 0 as Live } };
  private cut = { a: new THREE.Vector3(0, 0, 1), b: new THREE.Vector3(0, 0, 1), center: new THREE.Vector3() };

  constructor(private host: Kit3DHost) {
    this.root.name = "kit3d";
    host.scene.add(this.root);
    this.applyCut(0); // the cut planes are shared by every material: close the previous canvas's cut
  }

  get size(): number {
    return this.parts.size;
  }

  // ------------------------------------------------------------ values and lookups

  /** The live value of a number or a param name. */
  value(v: Live | undefined, fallback = 0): number {
    if (typeof v === "string") {
      const all = this.host.params();
      if (!(v in all)) throw new Error(`no param "${v}": ${hint(v, Object.keys(all))}add it first with param("${v}", min, max, value)`);
      return all[v];
    }
    return typeof v === "number" && Number.isFinite(v) ? v : fallback;
  }

  /** A part's state by id (throws with near misses); for motions that move parts. */
  part(id: string): Part {
    const p = this.parts.get(String(id));
    if (p) return p;
    const all = [...this.parts.keys()];
    throw new Error(`no part "${id}": ${hint(String(id), all)}parts: ${all.slice(0, 30).join(", ") || "none yet"}`);
  }

  /** The THREE object of a part, to move it yourself in onFrame. */
  get(id: string): THREE.Object3D {
    return this.part(id).obj;
  }

  /** Where `ref` is now, in world space. */
  anchor(ref: Ref): THREE.Vector3 {
    if (finite3(ref)) return this.root.localToWorld(vec(ref));
    const text = String(ref);
    if (this.parts.has(text)) return this.point(this.part(text), "center");
    const dot = text.lastIndexOf(".");
    if (dot < 0) return this.point(this.part(text), "center");
    return this.point(this.part(text.slice(0, dot)), text.slice(dot + 1));
  }

  private point(p: Part, name: string): THREE.Vector3 {
    p.obj.updateWorldMatrix(true, true);
    const own = p.anchors[name];
    if (own) return p.obj.localToWorld(own.clone());
    if ((BOX_ANCHORS as readonly string[]).includes(name)) {
      const box = new THREE.Box3().setFromObject(p.obj);
      const c = box.getCenter(new THREE.Vector3());
      // The model is fitted and centred, so "front" faces the starting camera (+z) and "top" is +y.
      const at: Record<string, THREE.Vector3> = {
        center: c,
        top: new THREE.Vector3(c.x, box.max.y, c.z),
        bottom: new THREE.Vector3(c.x, box.min.y, c.z),
        left: new THREE.Vector3(box.min.x, c.y, c.z),
        right: new THREE.Vector3(box.max.x, c.y, c.z),
        front: new THREE.Vector3(c.x, c.y, box.max.z),
        back: new THREE.Vector3(c.x, c.y, box.min.z),
      };
      return at[name];
    }
    const names = [...BOX_ANCHORS, ...Object.keys(p.anchors)];
    throw new Error(`no anchor "${name}" on part "${p.id}": ${hint(name, names)}anchors: ${names.join(", ")}`);
  }

  // ------------------------------------------------------------ materials

  material(spec: MaterialSpec | undefined, color?: string): THREE.Material {
    if (spec instanceof THREE.Material) return spec;
    const presets: Record<string, (o?: MatOptions) => THREE.Material> = { ...PRESETS, ...(MAT as Record<string, (o?: MatOptions) => THREE.Material>) };
    const named = (name: string, o: MatOptions): THREE.Material => {
      const make = presets[name];
      if (!make) throw new Error(`no material "${name}": ${hint(name, Object.keys(presets))}materials: ${Object.keys(presets).join(", ")}`);
      return make(o);
    };
    const tint: MatOptions = color ? { color } : {};
    if (spec === undefined) return named("steel", tint);
    if (typeof spec === "string") return named(spec, tint);
    const { preset, ...rest } = spec;
    return named(preset ?? "paint", { ...tint, ...rest });
  }

  // ------------------------------------------------------------ parts

  /** Adds `obj` (a mesh or group) as a part; returns its id. */
  add(obj: THREE.Object3D, o: Place = {}, extra: { anchors?: Record<string, Vec3>; axis?: Axis } = {}): string {
    if (this.parts.size >= MAX_PARTS) throw new Error(`too many parts (${MAX_PARTS}): merge repeated static pieces`);
    const id = o.id === undefined ? `part${++this.counter}` : String(o.id);
    if (id.includes(".")) throw new Error(`part id "${id}" may not contain a dot: "id.anchor" names an anchor`);
    if (this.parts.has(id)) this.remove(id);
    const parent = o.parent === undefined ? null : this.part(o.parent);
    if (o.at !== undefined && !finite3(o.at)) throw new Error(`${id}: at must be [x, y, z] numbers`);
    if (o.rotate !== undefined && !finite3(o.rotate)) throw new Error(`${id}: rotate must be [x, y, z] degrees`);
    if (o.at) obj.position.set(...o.at);
    if (o.rotate) obj.rotation.set(o.rotate[0] * DEG, o.rotate[1] * DEG, o.rotate[2] * DEG);
    obj.name = id;
    (parent?.obj ?? this.root).add(obj);
    if (o.xray) obj.traverse((m) => { m.userData.xray = true; });
    const anchors: Record<string, THREE.Vector3> = {};
    for (const [name, at] of Object.entries({ ...extra.anchors, ...o.anchors })) {
      if (!finite3(at)) throw new Error(`${id}: anchor ${name} must be [x, y, z]`);
      anchors[name] = vec(at);
    }
    this.parts.set(id, {
      id, obj, anchors, parent: parent?.id ?? null,
      base: obj.position.clone(),
      explode: o.explode ? (finite3(o.explode) ? vec(o.explode) : null) : null,
      xray: Boolean(o.xray), axis: extra.axis ?? "y", angle: 0, rest: obj.quaternion.clone(), rpm: null,
    });
    this.studio();
    return id;
  }

  /** A mesh part from any geometry (from kit3d.geo or THREE). */
  mesh(geo: THREE.BufferGeometry, o: Place = {}, extra: { anchors?: Record<string, Vec3>; axis?: Axis } = {}): string {
    if (!(geo instanceof THREE.BufferGeometry)) throw new Error("kit3d.part needs a geometry, like kit3d.geo.lathe([...])");
    const m = new THREE.Mesh(geo, this.material(o.material, o.color));
    m.castShadow = m.receiveShadow = true;
    return this.add(m, o, extra);
  }

  /** An empty group to hold other parts (give them parent: its id). */
  group(o: Place = {}): string {
    return this.add(new THREE.Group(), o);
  }

  /** Removes a part and everything fixed to it. */
  remove(id: string): void {
    const p = this.part(id);
    for (const child of [...this.parts.values()].filter((c) => c.parent === id)) this.remove(child.id);
    p.obj.removeFromParent();
    p.obj.traverse((m) => {
      const mesh = m as Partial<THREE.Mesh>;
      mesh.geometry?.dispose();
    });
    this.parts.delete(id);
    this.motions = this.motions.filter((m) => m.id !== id);
    this.flows = this.flows.filter((f) => f.id !== id);
  }

  /** Removes parts, labels and motions added after `ids` were the known part ids. */
  rollback(ids: ReadonlySet<string>, labels: number, motions: number): void {
    for (const id of [...this.parts.keys()]) if (!ids.has(id) && this.parts.has(id)) this.remove(id);
    for (const l of this.labels.splice(labels)) { l.sprite.removeFromParent(); l.line.removeFromParent(); }
    this.motions.splice(motions);
    // Fit again to what is left, so the view never stays on its way to a part that is gone.
    this.fitted = -1;
    this.fit();
  }

  snapshot(): { ids: Set<string>; labels: number; motions: number } {
    return { ids: new Set(this.parts.keys()), labels: this.labels.length, motions: this.motions.length };
  }

  // ------------------------------------------------------------ builders (machine-skill geometry)

  lathe(o: Place & { profile: [number, number][]; axis?: Axis; segments?: number }): string {
    if (!Array.isArray(o.profile) || o.profile.length < 3) throw new Error("lathe needs profile: at least 3 [radius, y] points, a closed outline");
    const ys = o.profile.map((p) => p[1]);
    return this.mesh(orient(GEO.lathe(o.profile, o.segments ?? 96), o.axis ?? "y"), o, {
      axis: o.axis ?? "y", anchors: this.axial(o.axis ?? "y", Math.min(...ys), Math.max(...ys)),
    });
  }

  shell(o: Place & { profile: [number, number][]; thickness: number; axis?: Axis }): string {
    const ys = o.profile.map((p) => p[1]);
    return this.mesh(orient(GEO.shell(o.profile, o.thickness), o.axis ?? "y"), o, { axis: o.axis ?? "y", anchors: this.axial(o.axis ?? "y", Math.min(...ys), Math.max(...ys)) });
  }

  tube(o: Place & { outer: number; inner?: number; length: number; axis?: Axis }): string {
    const h = o.length;
    return this.mesh(orient(GEO.tube(o.outer, o.inner ?? 0, h), o.axis ?? "y"), o, { axis: o.axis ?? "y", anchors: this.axial(o.axis ?? "y", -h / 2, h / 2) });
  }

  /** A solid round bar (a shaft, pin, axle). */
  shaft(o: Place & { radius: number; length: number; axis?: Axis }): string {
    const h = o.length;
    return this.mesh(orient(GEO.disc(o.radius, h, Math.min(o.radius, h) * 0.08), o.axis ?? "y"), o, { axis: o.axis ?? "y", anchors: this.axial(o.axis ?? "y", -h / 2, h / 2) });
  }

  disc(o: Place & { radius: number; thickness: number; hole?: number; axis?: Axis }): string {
    const h = o.thickness;
    return this.mesh(orient(GEO.disc(o.radius, h, undefined, 96, o.hole ?? 0), o.axis ?? "y"), o, {
      axis: o.axis ?? "y", anchors: { ...this.axial(o.axis ?? "y", -h / 2, h / 2), rim: this.radial(o.axis ?? "y", o.radius) },
    });
  }

  box(o: Place & { size: Vec3; round?: number }): string {
    if (!finite3(o.size)) throw new Error("box needs size: [width, height, depth] in metres");
    const [w, h, d] = o.size;
    return this.mesh(GEO.rbox(w, h, d, o.round ?? Math.min(w, h, d) * 0.08), o);
  }

  gear(o: Place & { teeth?: number; module?: number; width?: number; bore?: number; helix?: number; spokes?: number; axis?: Axis }): string {
    const teeth = Math.round(this.value(o.teeth, 24));
    const module = this.value(o.module, 0.002);
    const geo = GEO.gear({ teeth, module, width: o.width ?? module * 4, bore: o.bore ?? 0, helix: o.helix ?? 0, spokes: o.spokes ?? 0 });
    const axis = o.axis ?? "y";
    const id = this.mesh(orient(geo, axis, "z"), o, { axis, anchors: { pitch: this.radial(axis, (teeth * module) / 2) } });
    this.part(id).obj.userData.teeth = teeth;
    this.part(id).obj.userData.module = module;
    return id;
  }

  rotor(o: Place & { count?: number; inner: number; outer: number; chord?: number | [number, number]; thick?: number; twist?: number; pitch?: number; camber?: number; axis?: Axis }): string {
    const axis = o.axis ?? "y";
    const geo = GEO.rotor({ count: o.count ?? 24, axis, r0: o.inner, r1: o.outer, chord: o.chord ?? (o.outer - o.inner) * 0.4, thick: o.thick ?? 0.08, twist: o.twist ?? 0.6, pitch: o.pitch ?? 0.4, camber: o.camber ?? 0.06 });
    return this.mesh(geo, o, { axis, anchors: { tip: this.radial(axis, o.outer), hub: this.radial(axis, o.inner) } });
  }

  pipe(o: Place & { points: Vec3[]; radius: number }): string {
    if (!Array.isArray(o.points) || o.points.length < 2 || !o.points.every(finite3)) throw new Error("pipe needs points: at least two [x, y, z]");
    const pts = o.points;
    return this.mesh(GEO.pipe(pts, o.radius), o, { anchors: { start: pts[0], end: pts[pts.length - 1], mid: pts[Math.floor(pts.length / 2)] } });
  }

  bolts(o: Place & { count: number; radius: number; size: number; length?: number; axis?: Axis }): string {
    const axis = o.axis ?? "y";
    return this.mesh(orient(GEO.bolts(o.count, o.radius, o.size, o.length ?? o.size * 0.7), axis), { material: "steelDark", ...o }, { axis });
  }

  spring(o: Place & { radius: number; wire: number; turns: number; length: Live; axis?: Axis }): string {
    const len = this.value(o.length, 0.1);
    return this.mesh(orient(GEO.spring(o.radius, o.wire, o.turns, len), o.axis ?? "y"), o, { axis: o.axis ?? "y", anchors: this.axial(o.axis ?? "y", 0, len) });
  }

  /** A flat outline ([[x, y], ...] metres) given depth along +z. */
  extrude(o: Place & { outline: [number, number][]; holes?: [number, number][][]; depth: number }): string {
    if (!Array.isArray(o.outline) || o.outline.length < 3) throw new Error("extrude needs outline: at least 3 [x, y] points");
    const shape = new THREE.Shape(o.outline.map(([x, y]) => new THREE.Vector2(x, y)));
    for (const h of o.holes ?? []) shape.holes.push(new THREE.Path(h.map(([x, y]) => new THREE.Vector2(x, y))));
    return this.mesh(GEO.extrude(shape, o.depth), o);
  }

  /** A flat bar with round ends from its origin along +x: a crank arm, lever or linkage bar. */
  link(o: Place & { length: number; width?: number; thickness?: number }): string {
    const L = o.length, w = o.width ?? L * 0.18, t = o.thickness ?? w * 0.5, r = w / 2;
    const shape = new THREE.Shape();
    shape.absarc(0, 0, r, Math.PI / 2, (3 * Math.PI) / 2, false);
    shape.absarc(L, 0, r, -Math.PI / 2, Math.PI / 2, false);
    shape.closePath();
    for (const x of [0, L]) shape.holes.push(new THREE.Path().absarc(x, 0, r * 0.4, 0, Math.PI * 2, true));
    const geo = GEO.extrude(shape, t).translate(0, 0, -t / 2);
    return this.mesh(geo, o, { axis: "z", anchors: { start: [0, 0, 0], end: [L, 0, 0], mid: [L / 2, 0, 0] } });
  }

  private axial(axis: Axis, lo: number, hi: number): Record<string, Vec3> {
    return { start: this.along(axis, lo), end: this.along(axis, hi) };
  }

  /** A point `d` out from the axis (on the rim of a round part). */
  private radial(axis: Axis, d: number): Vec3 {
    return axis === "x" ? [0, d, 0] : [d, 0, 0];
  }

  private along(axis: Axis, d: number): Vec3 {
    return axis === "x" ? [d, 0, 0] : axis === "y" ? [0, d, 0] : [0, 0, d];
  }

  /** Makes a material glow from heat; returns the material (set .userData.heat.value = kelvin in onFrame). */
  hot(id: string, kelvin: Live = 900): void {
    this.get(id).traverse((m) => {
      const mat = (m as THREE.Mesh).material;
      if (mat instanceof THREE.MeshPhysicalMaterial) {
        heatGlow(mat, this.value(kelvin, 900));
        const heat = mat.userData.heat as { value: number };
        if (typeof kelvin === "string") this.drive(id, () => { heat.value = this.value(kelvin); }, "heat");
      }
    });
  }

  // ------------------------------------------------------------ labels

  /**
   * A label with a leader line to `target` ("id", "id.anchor" or [x, y, z]); returns its id. A label with
   * the same id, or the same text as one already shown, replaces it: a scene labels itself, and the model
   * often labels the same part again, so the newest "Piston" wins instead of two cluttering the view.
   */
  label(text: string, target: Ref, o: { side?: Label["side"]; value?: () => string; color?: string; id?: string } = {}): string {
    this.anchor(target); // fail now, not every frame
    const id = o.id ?? `label-${stableId(`${String(text)} ${JSON.stringify(target)}`)}`;
    const same = String(text).slice(0, 60).trim().toLowerCase();
    for (let i = this.labels.length - 1; i >= 0; i--) {
      const l = this.labels[i];
      if (l.id !== id && l.text.trim().toLowerCase() === same) { this.labels.splice(i, 1); l.sprite.removeFromParent(); l.line.removeFromParent(); }
    }
    const existing = this.labels.findIndex((l) => l.id === id);
    if (existing >= 0) for (const l of this.labels.splice(existing, 1)) { l.sprite.removeFromParent(); l.line.removeFromParent(); }
    const sprite = new THREE.Sprite(new THREE.SpriteMaterial({ depthTest: false, sizeAttenuation: false, transparent: true }));
    sprite.renderOrder = 999;
    const line = new THREE.Line(new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]), new THREE.LineBasicMaterial({ color: o.color ?? 0xe6e8ec, depthTest: false, transparent: true, opacity: 0.8 }));
    line.renderOrder = 998;
    line.frustumCulled = false;
    this.host.scene.add(sprite, line);
    const label: Label = { id, text: String(text).slice(0, 60), value: o.value ?? null, shown: "", side: o.side ?? null, target: () => this.anchor(target), sprite, line, width: 0 };
    this.paint(label);
    this.labels.push(label);
    return id;
  }

  private paint(l: Label): void {
    let value = "";
    try { value = l.value ? String(l.value()) : ""; } catch { value = "?"; }
    const text = value ? `${l.text}  ${value}` : l.text;
    if (text === l.shown) return;
    l.shown = text;
    const canvas = document.createElement("canvas");
    const g = canvas.getContext("2d");
    const scale = 2, h = LABEL_PX * scale, font = `500 ${Math.round(h * 0.62)}px Inter, "Segoe UI", system-ui, sans-serif`;
    let w = text.length * h * 0.5;
    if (g) { g.font = font; w = g.measureText(text).width + h * 0.8; }
    canvas.width = Math.ceil(w);
    canvas.height = h;
    if (g) {
      g.font = font;
      g.fillStyle = "rgba(20,22,26,0.82)";
      g.beginPath();
      g.roundRect(0, 0, canvas.width, h, h * 0.3);
      g.fill();
      g.fillStyle = "#f1f2f4";
      g.textBaseline = "middle";
      g.fillText(text, h * 0.4, h * 0.53);
    }
    const old = l.sprite.material.map;
    l.sprite.material.map = new THREE.CanvasTexture(canvas);
    l.sprite.material.map.colorSpace = THREE.SRGBColorSpace;
    l.sprite.material.needsUpdate = true;
    old?.dispose();
    l.width = canvas.width / scale;
  }

  private layoutLabels(): void {
    if (this.labels.length === 0) return;
    const cam = this.host.camera;
    // three.js refreshes world matrices only when it renders: refresh them now, or labels lag the camera and the parts
    cam.updateMatrixWorld();
    this.root.updateMatrixWorld(true);
    const size = this.host.renderer?.getSize(new THREE.Vector2()) ?? new THREE.Vector2(1280, 720);
    const W = size.x || 1280, H = size.y || 720;
    const toPx = (v: THREE.Vector3): THREE.Vector3 => { const p = v.clone().project(cam); return new THREE.Vector3((p.x + 1) * W / 2, (1 - p.y) * H / 2, p.z); };
    const middle = toPx(this.root.localToWorld(new THREE.Vector3()));
    const items = this.labels.map((l) => {
      this.paint(l);
      const at = l.target();
      const a = toPx(at);
      const dir = l.side === "left" ? new THREE.Vector2(-1, 0) : l.side === "right" ? new THREE.Vector2(1, 0) : l.side === "above" ? new THREE.Vector2(0, -1) : l.side === "below" ? new THREE.Vector2(0, 1)
        : new THREE.Vector2(a.x - middle.x, a.y - middle.y).normalize();
      if (dir.lengthSq() < 0.5) dir.set(1, 0);
      const p = new THREE.Vector2(a.x, a.y).addScaledVector(dir, LABEL_GAP_PX);
      return { l, at, a, p, right: dir.x >= 0 };
    });
    // Push overlapping labels apart until none overlap (a stack of n labels needs about n passes).
    for (let pass = 0, moved = true; pass < 40 && moved; pass++) {
      moved = false;
      for (let i = 0; i < items.length; i++) for (let j = i + 1; j < items.length; j++) {
        const A = items[i], B = items[j];
        const ax = A.right ? A.p.x : A.p.x - A.l.width, bx = B.right ? B.p.x : B.p.x - B.l.width;
        const overlapX = Math.min(ax + A.l.width, bx + B.l.width) - Math.max(ax, bx);
        const overlapY = LABEL_PX + 4 - Math.abs(A.p.y - B.p.y);
        if (overlapX > 0 && overlapY > 0) {
          const push = overlapY / 2 + 0.5, s = A.p.y <= B.p.y ? -1 : 1;
          A.p.y += s * push;
          B.p.y -= s * push;
          moved = true;
        }
      }
    }
    const P11 = cam.projectionMatrix.elements[5];
    for (const { l, at, a, p, right } of items) {
      p.x = Math.min(W - 8, Math.max(8, p.x));
      p.y = Math.min(H - LABEL_PX, Math.max(LABEL_PX, p.y));
      const world = new THREE.Vector3((p.x / W) * 2 - 1, 1 - (p.y / H) * 2, a.z).unproject(cam);
      l.sprite.position.copy(world);
      l.sprite.center.set(right ? 0 : 1, 0.5);
      const k = (2 / P11) / H;
      l.sprite.scale.set(l.width * k, LABEL_PX * k, 1);
      const pos = l.line.geometry.getAttribute("position") as THREE.BufferAttribute;
      pos.setXYZ(0, at.x, at.y, at.z);
      pos.setXYZ(1, world.x, world.y, world.z);
      pos.needsUpdate = true;
    }
  }

  // ------------------------------------------------------------ modes

  /** Moves parts apart along their explode vectors: 0 together, 1 apart. */
  explode(amount: Live = 1): void {
    if (typeof amount === "string") this.value(amount); // a wrong param name fails now, not every frame
    this.modes.explode.want = amount;
  }

  /** Turns casings marked xray: true to glass: 0 solid, 1 see-through. */
  xray(amount: Live = 1): void {
    if (typeof amount === "string") this.value(amount);
    this.modes.xray.want = amount;
  }

  /** Cuts the model open with solid section faces. a, b: directions of the removed region (b = a removes a half). */
  cutaway(o: { a?: Vec3; b?: Vec3; center?: Vec3; amount?: Live } | false = {}): void {
    if (o === false) { this.modes.cut.want = 0; return; }
    const a = vec(finite3(o.a) ? o.a : [0, 0, 1]).normalize();
    this.cut = { a, b: vec(finite3(o.b) ? o.b : [a.x, a.y, a.z]).normalize(), center: vec(finite3(o.center) ? o.center : [0, 0, 0]) };
    if (typeof o.amount === "string") this.value(o.amount);
    this.modes.cut.want = o.amount ?? 1;
  }

  private autoExplode(): void {
    const tops = [...this.parts.values()].filter((p) => p.parent === null && p.explode === null);
    if (tops.length < 2) return;
    const box = new THREE.Box3().setFromObject(this.root);
    const c = this.root.worldToLocal(box.getCenter(new THREE.Vector3()));
    const reach = box.getSize(new THREE.Vector3()).length() / this.root.scale.x * 0.35;
    for (const p of tops) {
      const pc = this.root.worldToLocal(new THREE.Box3().setFromObject(p.obj).getCenter(new THREE.Vector3()));
      const d = pc.sub(c);
      p.explode = d.lengthSq() < 1e-12 ? new THREE.Vector3() : d.normalize().multiplyScalar(reach);
    }
  }

  private applyModes(dt: number): void {
    for (const key of ["explode", "xray", "cut"] as const) {
      const m = this.modes[key];
      const want = Math.min(1, Math.max(0, this.value(m.want)));
      m.now += (want - m.now) * Math.min(1, dt * 4);
      if (Math.abs(want - m.now) < 1e-3) m.now = want;
    }
    if (this.modes.explode.now > 0) this.autoExplode();
    const e = ease.io(this.modes.explode.now);
    for (const p of this.parts.values()) p.obj.position.copy(p.base).addScaledVector(p.explode ?? new THREE.Vector3(), e);
    this.applyXray(this.modes.xray.now);
    this.applyCut(ease.io(this.modes.cut.now));
  }

  private applyXray(x: number): void {
    this.root.traverse((m) => {
      if (!m.userData.xray || !(m instanceof THREE.Mesh)) return;
      for (const mat of [m.material].flat() as THREE.Material[]) {
        if (mat.userData.xrayBase === undefined) mat.userData.xrayBase = { transparent: mat.transparent, opacity: mat.opacity };
        const base = mat.userData.xrayBase as { transparent: boolean; opacity: number };
        mat.transparent = base.transparent || x > 0.001;
        mat.opacity = base.opacity * (1 - 0.88 * x);
        mat.depthWrite = x < 0.5;
      }
      let edges = m.userData.xrayEdges as THREE.LineSegments | undefined;
      if (!edges && x > 0.001) {
        edges = new THREE.LineSegments(new THREE.EdgesGeometry(m.geometry, 28), new THREE.LineBasicMaterial({ color: 0xbcd4ff, transparent: true, opacity: 0 }));
        m.add(edges);
        m.userData.xrayEdges = edges;
      }
      if (edges) { (edges.material as THREE.LineBasicMaterial).opacity = 0.35 * x; edges.visible = x > 0.001; }
    });
  }

  private applyCut(c: number): void {
    this.root.updateWorldMatrix(true, false);
    const M = this.root.matrixWorld, N = new THREE.Matrix3().getNormalMatrix(M);
    const box = new THREE.Box3().setFromObject(this.root);
    const reach = box.isEmpty() ? 1 : box.getSize(new THREE.Vector3()).length() / Math.max(1e-6, this.root.scale.x);
    const sweep = reach * 0.6 * (1 - c);
    const set = (dir: THREE.Vector3, plane: THREE.Plane, u: { value: THREE.Vector4 }): void => {
      if (c <= 0.0005) { plane.set(new THREE.Vector3(0, 0, -1), 1e5); u.value.set(0, 0, -1, 1e5); return; }
      const pl = new THREE.Plane().setFromNormalAndCoplanarPoint(dir.clone().negate(), this.cut.center.clone().addScaledVector(dir, sweep)).applyMatrix4(M, N);
      plane.copy(pl);
      u.value.set(pl.normal.x, pl.normal.y, pl.normal.z, pl.constant);
    };
    set(this.cut.a, LAB_PLANES[0], CUT.a);
    set(this.cut.b, LAB_PLANES[1], CUT.b);
    CUT.hatch.value = 0.004 * FIT_SIZE;
    const cam = this.host.camera;
    cam.updateMatrixWorld(); // the cut projection needs this frame's camera, not the last render's
    this.root.updateMatrixWorld(true);
    CUT.proj.value.multiplyMatrices(cam.projectionMatrix, cam.matrixWorldInverse);
  }

  // ------------------------------------------------------------ mechanisms

  /**
   * Runs `run(time, dt)` every frame to move part `id`. One motion per (id, kind): sending the same kind
   * for the same part again replaces it. Assets use this for their motions (kind "orbit", "pulse", ...).
   */
  drive(id: string, run: Motion, kind = "motion"): string {
    this.motions = this.motions.filter((m) => !(m.id === id && m.kind === kind));
    this.motions.push({ id, kind, run });
    run(0, 0); // set speeds and poses now, so the first frame already turns and the still image is right
    return id;
  }

  private rpmOf(p: Part, rpm: Live | undefined): number {
    if (rpm !== undefined) p.rpm = this.value(rpm);
    return p.rpm ?? 0;
  }

  /** Turns a part about its own axis at `rpm`. */
  spin(o: { part: string; rpm: Live; axis?: Axis }): string {
    const p = this.part(o.part);
    if (o.axis) p.axis = o.axis;
    this.value(o.rpm);
    return this.drive(p.id, () => { p.rpm = this.value(o.rpm); });
  }

  /** Two meshing gears: the driven one turns the other way at teeth[0]/teeth[1] of the driver's speed. */
  gearPair(o: { driver: string; driven: string; rpm?: Live }): string {
    const a = this.part(o.driver), b = this.part(o.driven);
    const za = Number(a.obj.userData.teeth) || 1, zb = Number(b.obj.userData.teeth) || 1;
    b.angle = Math.PI / zb; // half a tooth, so teeth sit in gaps
    return this.drive(b.id, () => { b.rpm = (-this.rpmOf(a, o.rpm) * za) / zb; });
  }

  /** Two pulleys joined by a belt: same direction, speed in the inverse ratio of radii. */
  beltDrive(o: { driver: string; driven: string; radii: [number, number]; rpm?: Live }): string {
    const a = this.part(o.driver), b = this.part(o.driven);
    return this.drive(b.id, () => { b.rpm = (this.rpmOf(a, o.rpm) * o.radii[0]) / o.radii[1]; });
  }

  /**
   * Crank, connecting rod and piston that move as one. The crank turns about its axis at its origin;
   * the rod is built centred along +y with length `length`; the piston's origin is its wrist pin.
   * All three share a parent. `along` is the direction the piston slides.
   */
  crankSlider(o: { crank: string; rod: string; piston: string; radius: number; length: number; rpm?: Live; along?: Axis; phase?: number }): string {
    const crank = this.part(o.crank), rod = this.part(o.rod), piston = this.part(o.piston);
    if (rod.parent !== crank.parent || piston.parent !== crank.parent) throw new Error("crankSlider: crank, rod and piston must have the same parent");
    if (!(o.length > o.radius && o.radius > 0)) throw new Error("crankSlider: length must be longer than radius, both > 0");
    // perp is where the pin goes a quarter turn on: a positive turn about u takes s toward u x s
    const s = AXES[o.along ?? "y"].clone(), u = AXES[crank.axis].clone(), perp = new THREE.Vector3().crossVectors(u, s);
    if (perp.lengthSq() < 0.5) throw new Error("crankSlider: the crank's axis must be at right angles to along");
    const phase = (o.phase ?? 0) * DEG;
    const C = crank.base.clone();
    const up = new THREE.Vector3(0, 1, 0);
    return this.drive(piston.id, () => {
      this.rpmOf(crank, o.rpm);
      const th = crank.angle + phase, r = o.radius, l = o.length;
      const pin = C.clone().addScaledVector(s, r * Math.cos(th)).addScaledVector(perp, r * Math.sin(th));
      const x = r * Math.cos(th) + Math.sqrt(l * l - (r * Math.sin(th)) ** 2);
      const wrist = C.clone().addScaledVector(s, x);
      piston.base.copy(wrist);
      rod.base.copy(pin).add(wrist).multiplyScalar(0.5);
      rod.rest.setFromUnitVectors(up, wrist.clone().sub(pin).normalize());
    });
  }

  /**
   * A follower pushed by a turning cam: lift metres along `along` (negative pushes the other way).
   * profile "eccentric" (smooth over the whole turn) or "dwell" (rise, hold, fall, rest); or open: [from, to]
   * degrees of the cam's turn, a smooth lift only inside that window (valve timing). phase shifts the
   * timing in degrees of the cam's turn.
   */
  cam(o: { cam: string; follower: string; lift: number; rpm?: Live; along?: Axis; profile?: "eccentric" | "dwell"; open?: [number, number]; phase?: number }): string {
    const cam = this.part(o.cam), f = this.part(o.follower);
    if (o.open !== undefined && !(Array.isArray(o.open) && o.open.length === 2 && o.open.every(Number.isFinite) && o.open[1] > o.open[0] && o.open[1] - o.open[0] <= 360)) {
      throw new Error("cam open must be [from, to] degrees of the cam's turn, with from < to, at most 360 apart");
    }
    const s = AXES[o.along ?? "y"];
    // the follower's rest place, kept from the first cam on it so sending the cam again does not stack lifts
    const base = ((f.obj.userData.camBase as THREE.Vector3 | undefined) ??= f.base.clone()).clone();
    const phase = (o.phase ?? 0) / 360;
    return this.drive(f.id, () => {
      this.rpmOf(cam, o.rpm);
      const t = (((cam.angle / (2 * Math.PI) + phase) % 1) + 1) % 1;
      let k: number;
      if (o.open) {
        const from = o.open[0] / 360, span = (o.open[1] - o.open[0]) / 360;
        const x = (((t - from) % 1) + 1) % 1;
        k = x < span ? (1 - Math.cos((x / span) * 2 * Math.PI)) / 2 : 0;
      } else if (o.profile === "dwell") k = t < 0.3 ? ease.io(t / 0.3) : t < 0.5 ? 1 : t < 0.8 ? 1 - ease.io((t - 0.5) / 0.3) : 0;
      else k = (1 - Math.cos(t * 2 * Math.PI)) / 2;
      f.base.copy(base).addScaledVector(s, o.lift * k);
    }, "cam");
  }

  /** How far a turning part has turned, in radians since it started (crank angle, cam angle). */
  angleOf(id: string): number {
    return this.part(id).angle;
  }

  /**
   * A four-bar linkage in the plane at right angles to the crank's axis. crank, coupler and rocker are
   * kit3d.link bars (pivot at origin, along +x); the crank and rocker pivots stay where they were placed.
   */
  linkage4bar(o: { crank: string; coupler: string; rocker: string; lengths: [number, number, number]; rpm?: Live }): string {
    const crank = this.part(o.crank), coupler = this.part(o.coupler), rocker = this.part(o.rocker);
    const [a, b, c] = o.lengths;
    const A = crank.base.clone(), D = rocker.base.clone();
    const n = AXES[crank.axis], ex = new THREE.Vector3(1, 0, 0);
    const e1 = Math.abs(n.dot(ex)) > 0.9 ? new THREE.Vector3(0, 1, 0) : ex.clone().sub(n.clone().multiplyScalar(n.dot(ex))).normalize();
    const e2 = new THREE.Vector3().crossVectors(n, e1);
    const in2 = (v: THREE.Vector3): THREE.Vector2 => new THREE.Vector2(v.dot(e1), v.dot(e2));
    const out3 = (v: THREE.Vector2, z: number): THREE.Vector3 => e1.clone().multiplyScalar(v.x).addScaledVector(e2, v.y).addScaledVector(n, z);
    const zA = A.dot(n), zD = D.dot(n);
    const a2 = in2(A), d2 = in2(D);
    const turn = (p: Part, ang: number): void => { p.rest.setFromAxisAngle(n, ang); p.angle = 0; p.rpm = null; };
    let th = 0;
    return this.drive(coupler.id, (_t, dt) => {
      const rpm = o.rpm === undefined ? crank.rpm ?? 0 : this.value(o.rpm);
      th += rpm * 2 * Math.PI / 60 * dt;
      const B = a2.clone().add(new THREE.Vector2(Math.cos(th), Math.sin(th)).multiplyScalar(a));
      const BD = d2.clone().sub(B), dist = BD.length();
      if (dist > b + c || dist < Math.abs(b - c) || dist < 1e-9) return; // cannot close at this angle: hold
      const along = (b * b - c * c + dist * dist) / (2 * dist), h = Math.sqrt(Math.max(0, b * b - along * along));
      const mid = B.clone().addScaledVector(BD, along / dist);
      const C = mid.clone().add(new THREE.Vector2(-BD.y, BD.x).multiplyScalar(h / dist));
      turn(crank, th);
      turn(rocker, Math.atan2(C.y - d2.y, C.x - d2.x));
      coupler.base.copy(out3(B, (zA + zD) / 2));
      turn(coupler, Math.atan2(C.y - B.y, C.x - B.x));
    });
  }

  // ------------------------------------------------------------ flow

  /** Particles streaming along a path of points (air through a duct, blood through a vessel). */
  flow(o: { points: Vec3[]; count?: number; color?: string; speed?: Live; size?: number; parent?: string; id?: string }): string {
    if (!Array.isArray(o.points) || o.points.length < 2 || !o.points.every(finite3)) throw new Error("flow needs points: at least two [x, y, z]");
    const curve = new THREE.CatmullRomCurve3(o.points.map(vec));
    const n = Math.min(2000, Math.max(1, Math.round(o.count ?? 200)));
    const u = Array.from({ length: n }, (_, i) => i / n);
    const jitter = Array.from({ length: n * 3 }, () => (Math.random() - 0.5));
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(new Float32Array(n * 3), 3));
    const pts = new THREE.Points(geo, new THREE.PointsMaterial({ color: o.color ?? "#7fd3ff", size: o.size ?? 0.03, transparent: true, opacity: 0.85, depthWrite: false }));
    const id = this.add(pts, { id: o.id, parent: o.parent });
    const length = curve.getLength(), spread = (o.size ?? 0.03) * 2;
    const run: Motion = (_t, dt) => {
      const pos = geo.getAttribute("position") as THREE.BufferAttribute;
      const v = this.value(o.speed, 0.3) / Math.max(1e-6, length);
      for (let i = 0; i < n; i++) {
        u[i] = (u[i] + v * dt) % 1;
        const p = curve.getPointAt(u[i]);
        pos.setXYZ(i, p.x + jitter[i * 3] * spread, p.y + jitter[i * 3 + 1] * spread, p.z + jitter[i * 3 + 2] * spread);
      }
      pos.needsUpdate = true;
    };
    run(0, 0);
    this.flows.push({ id, run, obj: pts });
    return id;
  }

  // ------------------------------------------------------------ effects (ported from machine-skill, see fx.ts)

  /** A steady stream of hot sparks from a point (grinding, welding, a short circuit). rate per second may be a slider. */
  sparks(o: { id?: string; at?: Vec3; parent?: string; rate?: Live; speed?: number; dir?: Vec3; ground?: number }): string {
    if (typeof o.rate === "string") this.value(o.rate);
    const fx = new Sparks();
    const id = this.add(fx.obj, { id: o.id, parent: o.parent });
    const from = vec(finite3(o.at) ? o.at : [0, 0, 0]);
    const dir = finite3(o.dir) ? vec(o.dir).normalize() : null;
    const ground = Number.isFinite(o.ground) ? Number(o.ground) : Math.min(0, from.y);
    let owed = 0;
    this.drive(id, (_t, dt) => {
      owed += Math.max(0, this.value(o.rate, 120)) * dt;
      const n = Math.floor(owed);
      owed -= n;
      if (n > 0) fx.emit(from, n, o.speed ?? 3, dir);
      fx.update(dt, ground, this.host.renderer?.domElement.height || 720);
    }, "sparks");
    return id;
  }

  /** A rocket or jet exhaust plume from the nozzle exit at `at`, down -Y (turn it with rotate). power 0..1 may be a slider. */
  plume(o: Place & { radius?: number; length?: number; kind?: "rocket" | "jet"; shocks?: number; power?: Live }): string {
    if (!(Number(o.radius) > 0)) throw new Error("plume needs radius: the nozzle exit radius in metres, above 0");
    if (typeof o.power === "string") this.value(o.power);
    const radius = Number(o.radius);
    const { obj, u } = plume({ radius, length: o.length ?? radius * 12, kind: o.kind, shocks: o.shocks });
    const id = this.add(obj, o);
    this.drive(id, (_t, dt) => {
      u.uT.value += dt;
      u.uP.value = clamp(this.value(o.power, 1), 0, 1);
      obj.visible = u.uP.value > 0.01;
    }, "plume");
    return id;
  }

  // ------------------------------------------------------------ frame

  /** Sets the studio lighting once there is a renderer: with the first part, or before it on a prepared stage. */
  studio(): void {
    const r = this.host.renderer;
    if (this.studioReady || !r) return;
    this.studioReady = true;
    r.localClippingEnabled = true;
    r.toneMapping = THREE.NeutralToneMapping;
    r.toneMappingExposure = 1.2;
    r.shadowMap.enabled = true;
    r.shadowMap.type = THREE.PCFSoftShadowMap;
    try { this.host.scene.environment = studioEnvironment(r, "night"); } catch { /* lighting stays as it was */ }
    this.host.scene.environmentIntensity = 1.4; // dark cast iron and steel need more of the soft boxes to read
    this.lights();
    const obj = studioFloor();
    obj.position.y = -1.2;
    this.host.scene.add(obj);
    this.floor = { obj, y: obj.position.y };
  }

  /**
   * Turns the canvas's plain lights into a studio rig once a kit3d model is on stage (raw THREE scenes keep
   * them as they are): the hemisphere fill drops, since the studio environment already fills and a strong one
   * flattens metal and cut faces; the sun becomes a warm key that casts soft shadows (contact shading inside
   * assemblies); and a cool rim light separates the model from the dark background. The model is fitted to
   * about FIT_SIZE units at the origin, so a fixed shadow box covers it.
   */
  private lights(): void {
    const scene = this.host.scene;
    for (const l of scene.children) {
      if (l instanceof THREE.HemisphereLight) l.intensity = 0.35;
      else if (l instanceof THREE.DirectionalLight && !l.userData.kit3d) {
        l.color.set(0xfff1e0);
        l.intensity = 2.2;
        l.castShadow = true;
        l.shadow.mapSize.set(2048, 2048);
        const half = FIT_SIZE * 1.1, cam = l.shadow.camera;
        [cam.left, cam.right, cam.top, cam.bottom, cam.near, cam.far] = [-half, half, half, -half, 0.5, 40];
        cam.updateProjectionMatrix();
        l.shadow.bias = -0.0004;
        l.shadow.normalBias = 0.02;
      }
    }
    const rim = new THREE.DirectionalLight(0xcfe0ff, 1.1);
    rim.position.set(-6, 4, -7);
    rim.userData.kit3d = true;
    scene.add(rim);
  }

  /** Scales and centres the model so its longest side is about 4 units, once per change in part count. */
  fit(): void {
    // Code that places the model itself has no known underside for the floor.
    if (this.floor) this.floor.obj.visible = this.autoFit;
    if (!this.autoFit || this.parts.size === this.fitted) return;
    this.fitted = this.parts.size;
    const from = { scale: this.root.scale.x, position: this.root.position.clone() };
    this.root.scale.setScalar(1);
    this.root.position.set(0, 0, 0);
    this.root.updateWorldMatrix(true, true);
    const box = new THREE.Box3();
    for (const p of this.parts.values()) if (!(p.obj instanceof THREE.Points) && !p.obj.userData.fx) box.expandByObject(p.obj);
    if (box.isEmpty()) {
      this.root.scale.setScalar(from.scale);
      this.root.position.copy(from.position);
      return;
    }
    const size = box.getSize(new THREE.Vector3()), k = FIT_SIZE / Math.max(size.x, size.y, size.z, 1e-18); // the floor only guards an empty box: atoms are ~1e-10 m
    const to = { scale: k, position: box.getCenter(new THREE.Vector3()).multiplyScalar(-k) };
    if (this.floor) this.floor.y = -(size.y * k) / 2 - FLOOR_GAP;
    if (!this.placed) {
      // The first part of a scene has no earlier view to move from.
      this.placed = true;
      this.glide = null;
      this.root.scale.setScalar(to.scale);
      this.root.position.copy(to.position);
      return;
    }
    // A later part: keep the view the user is looking at and move to the new fit over the next frames.
    this.root.scale.setScalar(from.scale);
    this.root.position.copy(from.position);
    this.glide = { from, to, t: 0 };
  }

  /** Moves the model toward its wanted fit, so a part that lands does not make the view jump. */
  private settle(dt: number): void {
    const f = this.floor;
    if (f) {
      const left = f.y - f.obj.position.y;
      f.obj.position.y = Math.abs(left) < 1e-3 ? f.y : f.obj.position.y + left * Math.min(1, dt * 8);
    }
    const g = this.glide;
    if (!g) return;
    g.t = Math.min(1, g.t + dt / GLIDE_SECONDS);
    const e = 1 - (1 - g.t) ** 2;
    this.root.scale.setScalar(g.from.scale + (g.to.scale - g.from.scale) * e);
    this.root.position.lerpVectors(g.from.position, g.to.position, e);
    if (g.t >= 1) this.glide = null;
  }

  /** Runs `work` with the model at the fit it is gliding to, then puts the glide back: a snapshot shows the finished view. */
  atRest<T>(work: () => T): T {
    const g = this.glide;
    if (!g) return work();
    const now = { scale: this.root.scale.x, position: this.root.position.clone() };
    this.root.scale.setScalar(g.to.scale);
    this.root.position.copy(g.to.position);
    // No glide while `work` runs, or an update inside it would move the model back.
    this.glide = null;
    try {
      return work();
    } finally {
      this.glide = g;
      this.root.scale.setScalar(now.scale);
      this.root.position.copy(now.position);
    }
  }

  /** True while the model itself moves: a motion, a flow, a mode on its way or a live label. */
  moves(): boolean {
    const settling = Object.values(this.modes).some((m) => typeof m.want === "string" || Math.abs(m.now - this.value(m.want)) > 1e-3);
    return this.motions.length > 0 || this.flows.length > 0 || settling || this.labels.some((l) => l.value);
  }

  /** True while anything on screen changes, the glide to a new fit included, so the canvas keeps drawing. */
  animating(): boolean {
    return this.moves() || this.glide !== null || (this.floor !== null && this.floor.obj.position.y !== this.floor.y);
  }

  update(time: number, dt: number): void {
    this.settle(dt);
    // Turn first, then run the motions on this frame's angles, so a rod never lags its crank by a frame.
    for (const p of this.parts.values()) if (p.rpm !== null) p.angle += (p.rpm * 2 * Math.PI / 60) * dt;
    for (const m of this.motions) m.run(time, dt);
    for (const p of this.parts.values()) {
      if (p.rpm !== null || p.angle !== 0) p.obj.quaternion.copy(p.rest).multiply(new THREE.Quaternion().setFromAxisAngle(AXES[p.axis], p.angle));
      else p.obj.quaternion.copy(p.rest);
    }
    for (const f of this.flows) f.run(time, dt);
    this.applyModes(dt);
    this.layoutLabels();
  }
}

/** What element code sees as `kit3d`. */
export function kit3dApi(k: Kit3D): Record<string, unknown> {
  const api: Record<string, unknown> = {
    part: (geo: THREE.BufferGeometry, o?: Place) => k.mesh(geo, o),
    group: (o?: Place) => k.group(o),
    add: (obj: THREE.Object3D, o?: Place) => k.add(obj, o),
    get: (id: string) => k.get(id),
    anchor: (ref: Ref) => k.anchor(ref),
    remove: (id: string) => k.remove(id),
    material: (spec: MaterialSpec, color?: string) => k.material(spec, color),
    label: (text: string, target: Ref, o?: Parameters<Kit3D["label"]>[2]) => k.label(text, target, o),
    explode: (a?: Live) => k.explode(a),
    xray: (a?: Live) => k.xray(a),
    cutaway: (o?: Parameters<Kit3D["cutaway"]>[0]) => k.cutaway(o),
    hot: (id: string, kelvin?: Live) => k.hot(id, kelvin),
    angleOf: (id: string) => k.angleOf(id),
    fit: (on = true) => { k.autoFit = Boolean(on); },
    geo: strict({ ...GEO }, "kit3d.geo builder"),
    mat: strict({ ...PRESETS, ...MAT }, "kit3d.mat material"),
  };
  for (const name of ["lathe", "shell", "tube", "shaft", "disc", "box", "gear", "rotor", "pipe", "bolts", "spring", "extrude", "link",
    "spin", "gearPair", "beltDrive", "crankSlider", "cam", "linkage4bar", "flow", "sparks", "plume"] as const) {
    const f = k[name] as (o: never) => string;
    const makesPart = !["spin", "gearPair", "beltDrive", "crankSlider", "cam", "linkage4bar"].includes(name);
    api[name] = (o: never) => f.call(k, (makesPart ? withStableId(name, [o ?? {}])[0] : o ?? {}) as never);
  }
  return api;
}
