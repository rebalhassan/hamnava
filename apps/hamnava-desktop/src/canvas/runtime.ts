// Runs inside the sandboxed canvas page (see src-tauri/src/windows/canvas.rs).
// Rust calls window.__canvas(element) once per element the agent sends, and
// window.__prepare(stage) first when the agent opens the canvas before it draws.
import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { paramRange, runChunk } from "./chunk";
import { assetKitApi } from "./assets/api";
import { BOARD, Kit, PAPER } from "./kit";
import { strict } from "./nearest";
import { Kit3D } from "./kit3d/kit3d";
import { assetKit3dApi } from "./assets/api3d";

// Matches CanvasSize::dimensions in crates/hamnava-agent/src/tool.rs.
const SIZES = {
  wide: BOARD,
  large: { width: 1600, height: 900 },
  square: { width: 1080, height: 1080 },
  tall: { width: 810, height: 1440 },
} as const;

interface CanvasElement {
  mode: "3d" | "2d";
  title: string;
  fresh: boolean;
  size?: keyof typeof SIZES | null;
  code: string;
}
type Stage = Pick<CanvasElement, "mode" | "title" | "size">;
type Frame = (time: number, delta: number) => void;
type Point = [number, number];
interface Ink { color?: string; width?: number; size?: number }

const MAX_PARAMS = 12;
const PEN_SPEED = 14; // board pixels per frame
const INK = "#1f2328"; // dark pen on the white 2D board
const BOARD_PAPER = "#ffffff";
const SCENE_BACKGROUND = 0x14161a;
const HAND = '"Segoe Script", "Bradley Hand", "Comic Sans MS", cursive';
// Names the element code sees as undefined. Not the boundary (the origin sandbox is); it keeps honest code honest.
const HIDDEN = ["window", "document", "globalThis", "self", "top", "parent", "fetch", "XMLHttpRequest", "WebSocket"];

interface CanvasResult { error: string | null; notes: string[] }
// 3D has no kit: say so rather than "undefined is not an object".
const NO_KIT = new Proxy({}, { get: () => { throw new Error("kit exists only in mode 2d: in 3d use kit3d, or send this element again with mode 2d and fresh true"); } });
const NO_KIT3D = new Proxy({}, { get: () => { throw new Error("kit3d exists only in mode 3d: in 2d use kit, or send this element again with mode 3d and fresh true"); } });

const stage = document.getElementById("stage") as HTMLElement;
const sliders = document.getElementById("params") as HTMLElement;

let mode: CanvasElement["mode"] | null = null;
let renderer: THREE.WebGLRenderer | null = null;
let scene: THREE.Scene | null = null;
let camera: THREE.PerspectiveCamera | null = null;
let controls: OrbitControls | null = null;
// 2D: `board` is the visible canvas; element code draws on `ctx`, a transparent ink layer laid over the kit's parts.
let board: CanvasRenderingContext2D | null = null;
let ctx: CanvasRenderingContext2D | null = null;
let kit: Kit | null = null;
let kit3d: Kit3D | null = null;
let measurer: CanvasRenderingContext2D | null = null;
let state: Record<string, unknown> = {};
let params: Record<string, number> = {};
let frames: Frame[] = [];
let ink: Generator<void>[] = [];
let dirty = true;
// The stage the agent opened, while nothing is drawn on it yet: the model is still working out the first part.
let waiting: Stage | null = null;
// Errors from frame callbacks and pen strokes, reported with the next element.
let late: string[] = [];

const fail = (err: unknown): void => {
  if (late.length < 3) late.push(err instanceof Error ? err.message : String(err));
};

function dispose(scene: THREE.Scene | null, controls: OrbitControls | null, renderer: THREE.WebGLRenderer | null): void {
  scene?.traverse((object) => {
    const mesh = object as Partial<THREE.Mesh>;
    mesh.geometry?.dispose();
    for (const material of [mesh.material ?? []].flat()) {
      for (const value of Object.values(material)) if (value instanceof THREE.Texture) value.dispose();
      material.dispose();
    }
  });
  controls?.dispose();
  renderer?.dispose();
  // Dropping the canvas alone leaves the GL context alive until garbage collection.
  renderer?.forceContextLoss();
}

function resize(): void {
  if (!renderer || !camera) return;
  renderer.setSize(window.innerWidth, window.innerHeight, false);
  camera.aspect = window.innerWidth / window.innerHeight;
  camera.updateProjectionMatrix();
  dirty = true;
}

function reset({ mode: next, size }: CanvasElement): void {
  renderer = scene = camera = controls = ctx = board = kit = kit3d = null;
  stage.replaceChildren();
  sliders.replaceChildren();
  [state, params, frames, ink, late] = [{}, {}, [], [], []];
  mode = next;
  const canvas = stage.appendChild(document.createElement("canvas"));
  const density = Math.min(window.devicePixelRatio, 2);
  // The letterbox around the 2D board matches its paper, so the whole window reads white.
  document.body.style.background = next === "2d" ? BOARD_PAPER : "";
  if (next === "2d") {
    const dimensions = SIZES[size ?? "wide"];
    canvas.style.objectFit = "contain";
    canvas.width = Math.round(dimensions.width * density);
    canvas.height = Math.round(dimensions.height * density);
    const layer = document.createElement("canvas");
    layer.width = canvas.width;
    layer.height = canvas.height;
    board = canvas.getContext("2d");
    ctx = layer.getContext("2d");
    if (!board || !ctx) throw new Error("2d canvas is unavailable");
    const [x, y] = [canvas.width / dimensions.width, canvas.height / dimensions.height];
    board.scale(x, y);
    ctx.scale(x, y);
    kit = new Kit(measure, dimensions);
    compose(0);
    return;
  }
  renderer = new THREE.WebGLRenderer({ canvas, antialias: true, powerPreference: "low-power" });
  renderer.setPixelRatio(density);
  scene = new THREE.Scene();
  scene.background = new THREE.Color(SCENE_BACKGROUND);
  scene.add(new THREE.HemisphereLight(0xffffff, 0x333340, 1.2));
  const sun = new THREE.DirectionalLight(0xffffff, 1.5);
  sun.position.set(5, 8, 6);
  scene.add(sun);
  camera = new THREE.PerspectiveCamera(50, 1, 0.1, 1000);
  camera.position.set(4, 3, 6);
  controls = new OrbitControls(camera, canvas);
  controls.addEventListener("change", () => { dirty = true; });
  kit3d = new Kit3D({ scene, camera, renderer, params: () => params });
  resize();
}

function param(name: string, min: number, max: number, value: number, step?: number): void {
  name = String(name).slice(0, 40);
  if (name in params || Object.keys(params).length >= MAX_PARAMS) return;
  [min, max, value] = paramRange(Number(min), Number(max), Number(value));
  params[name] = value;
  const label = sliders.appendChild(document.createElement("label"));
  const text = label.appendChild(document.createElement("span"));
  const input = label.appendChild(document.createElement("input"));
  Object.assign(input, { type: "range", min: String(min), max: String(max), step: String(Number(step) > 0 ? step : (max - min) / 100), value: String(value) });
  const show = (): void => { text.textContent = `${name}: ${params[name]}`; };
  input.addEventListener("input", () => {
    params[name] = input.valueAsNumber;
    dirty = true;
    show();
  });
  show();
}

function styled(c: CanvasRenderingContext2D, style: Ink): void {
  c.strokeStyle = c.fillStyle = style.color ?? INK;
  c.lineWidth = style.width ?? 3;
  c.lineCap = c.lineJoin = "round";
}

/** Draws a line through `points` at pen speed, so it appears drawn by hand. */
function stroke(points: Point[], style: Ink = {}): void {
  ink.push((function* (): Generator<void> {
    for (let i = 1; i < points.length; i++) {
      const [from, to] = [points[i - 1], points[i]];
      const steps = Math.max(1, Math.ceil(Math.hypot(to[0] - from[0], to[1] - from[1]) / PEN_SPEED));
      for (let s = 0; s < steps; s++) {
        const at = (k: number): Point => [from[0] + (to[0] - from[0]) * k / steps, from[1] + (to[1] - from[1]) * k / steps];
        if (!ctx) return;
        ctx.save();
        styled(ctx, style);
        ctx.beginPath();
        ctx.moveTo(...at(s));
        ctx.lineTo(...at(s + 1));
        ctx.stroke();
        ctx.restore();
        yield;
      }
    }
  })());
}

/** Writes `text` one letter at a time in a handwriting font, each letter slightly off true. */
function write(text: string, x: number, y: number, style: Ink = {}): void {
  ink.push((function* (): Generator<void> {
    for (const letter of String(text).slice(0, 200)) {
      if (!ctx) return;
      ctx.save();
      styled(ctx, style);
      ctx.font = `${style.size ?? 36}px ${HAND}`;
      ctx.translate(x, y + Math.random() * 2 - 1);
      ctx.rotate((Math.random() - 0.5) * 0.06);
      ctx.fillText(letter, 0, 0);
      x += ctx.measureText(letter).width;
      ctx.restore();
      yield;
      yield;
    }
  })());
}

function measure(text: string, font: string): number {
  measurer ??= document.createElement("canvas").getContext("2d");
  if (!measurer) return text.length * 16;
  measurer.font = font;
  return measurer.measureText(text).width;
}

/** Draws the 2D board at `time`: paper (the kit's once it has parts), the kit's parts, then the ink layer. */
function compose(at: number): void {
  if (!board || !ctx || !kit) return;
  const { width, height } = kit.dimensions;
  const styled = kit.size > 0 || waiting !== null;
  document.body.style.background = styled ? PAPER : BOARD_PAPER;
  if (styled) {
    kit.render(board, at);
  } else {
    board.fillStyle = BOARD_PAPER;
    board.fillRect(0, 0, width, height);
  }
  board.drawImage(ctx.canvas, 0, 0, width, height);
}

/**
 * Opens the canvas the first part will land on: the 2D paper with its title, or the lit 3D studio. It is the
 * real board, not a stand-in, so nothing is swapped when the part arrives. What is already drawn stays.
 */
function prepare(next: Stage): CanvasResult {
  if (mode) return { error: null, notes: [] };
  try {
    waiting = next;
    reset({ ...next, fresh: true, code: "" });
    if (kit) {
      kit.now = time;
      kit.title(next.title);
    }
    kit3d?.studio();
    document.title = next.title;
    return { error: null, notes: [] };
  } catch (err) {
    // The first part sets the stage up again and reports what is wrong.
    mode = null;
    waiting = null;
    return { error: err instanceof Error ? err.message : String(err), notes: [] };
  }
}

/** Adds an element; the first one lands on the stage that was opened for it. */
function add(element: CanvasElement): CanvasResult {
  if (!waiting) return place(element);
  const opened = waiting;
  waiting = null;

  const size = element.size ?? opened.size ?? "wide";
  const first = { ...element, size, fresh: true };
  const joins = opened.mode === element.mode && (element.mode === "3d" || size === (opened.size ?? "wide"));
  let result = joins ? append(first) : place(first);
  // Raw three.js without a kit3d part keeps the plain lights: run it on a stage of its own.
  if (joins && result.error === null && kit3d?.size === 0) result = place(first);
  if (result.error !== null) {
    // Half of a failed part may be on the stage, so the next try gets a clean one.
    dispose(scene, controls, renderer);
    mode = null;
    prepare({ mode: element.mode, title: element.title, size });
  }
  return result;
}

/** A replacement owns new resources; keep the previous ones until it succeeds. */
function place(element: CanvasElement): CanvasResult {
  if (!element.fresh && mode && mode !== element.mode) {
    return { error: "changing canvas mode requires fresh true", notes: [] };
  }
  if (!element.fresh && mode) return append(element);

  const previous = { mode, renderer, scene, camera, controls, board, ctx, kit, kit3d, state, params, frames, ink, late, dirty };
  const drawing = Array.from(stage.childNodes);
  const settings = Array.from(sliders.childNodes);
  const background = document.body.style.background;
  let result: CanvasResult;
  try {
    reset(element);
    result = append(element);
  } catch (err) {
    result = { error: err instanceof Error ? err.message : String(err), notes: [] };
  }
  if (result.error === null) {
    dispose(previous.scene, previous.controls, previous.renderer);
  } else {
    dispose(scene, controls, renderer);
    ({ mode, renderer, scene, camera, controls, board, ctx, kit, kit3d, state, params, frames, ink, late, dirty } = previous);
    stage.replaceChildren(...drawing);
    sliders.replaceChildren(...settings);
    document.body.style.background = background;
  }
  return result;
}

function append(element: CanvasElement): CanvasResult {
  const api = {
    ...Object.fromEntries(HIDDEN.map((name) => [name, undefined])),
    THREE, scene, camera, controls, ctx, state, params, param, stroke, write,
    ...kit?.dimensions,
    kit: kit ? strict(assetKitApi(kit), "kit part") : NO_KIT,
    kit3d: kit3d ? strict(assetKit3dApi(kit3d), "kit3d part") : NO_KIT3D,
    onFrame: (frame: Frame) => { frames.push(frame); },
  };
  const notes = late.splice(0).map((message) => `an earlier onFrame callback or stroke failed and was removed (${message})`);
  if (kit) kit.now = time;
  const snap = kit?.mark();
  const snap3d = kit3d?.snapshot();
  const queued = { frames: frames.length, ink: ink.length };
  dirty = true;
  let error = runChunk(element.code, api);
  if (error === null) {
    try {
      kit3d?.fit();
      if (kit && snap) notes.push(...kit.notes(snap));
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    }
  }
  if (error !== null) {
    frames.length = queued.frames;
    ink.length = queued.ink;
    if (kit && snap) kit.rollback(snap);
    if (kit3d && snap3d) kit3d.rollback(snap3d.ids, snap3d.labels, snap3d.motions);
  } else {
    document.title = element.title;
  }
  return { error, notes };
}

const LOOK_WIDTH = 1280;
const LOOK_QUALITY = 0.8;

/** What the canvas shows now, for the model's first look in a new run; null when it shows nothing. */
function look(): { image: string; width: number; height: number; mode: string; title: string; animated: boolean } | null {
  const source = stage.querySelector("canvas");
  if (!mode || !source || waiting) return null;
  // Finish strokes the pen is still drawing, so the model sees the whole drawing.
  for (const pen of ink.splice(0)) {
    try { while (!pen.next().done); } catch (err) { fail(err); }
  }
  // WebGL clears its buffer after each frame; render in this same task to read it.
  const render = (): void => {
    kit3d?.update(time, 0);
    if (renderer && scene && camera) renderer.render(scene, camera);
  };
  // A part that just landed is still gliding into view: show the model where it will rest.
  if (kit3d) kit3d.atRest(render);
  else render();
  // Show every kit part fully drawn.
  compose(time + 600);
  // A 2D board comes back at board size, so its pixels are board coordinates.
  const scale = Math.min(1, LOOK_WIDTH / source.width);
  const copy = document.createElement("canvas");
  copy.width = kit?.dimensions.width ?? Math.max(1, Math.round(source.width * scale));
  copy.height = kit?.dimensions.height ?? Math.max(1, Math.round(source.height * scale));
  copy.getContext("2d")?.drawImage(source, 0, 0, copy.width, copy.height);
  return {
    image: copy.toDataURL("image/jpeg", LOOK_QUALITY),
    width: copy.width,
    height: copy.height,
    mode,
    title: document.title,
    animated: frames.length > 0 || (kit?.animating(Infinity) ?? false) || (kit3d?.moves() ?? false),
  };
}

let last = performance.now();
let time = 0;
// requestAnimationFrame stops while the window is hidden, so an unseen canvas costs nothing.
function tick(now: number): void {
  requestAnimationFrame(tick);
  const delta = Math.min((now - last) / 1000, 0.1);
  last = now;
  time += delta;
  frames = frames.filter((frame) => {
    try { frame(time, delta); return true; } catch (err) { fail(err); return false; }
  });
  try {
    if (ink[0]?.next().done) { ink.shift(); dirty = true; }
  } catch (err) {
    ink.shift();
    dirty = true;
    fail(err);
  }
  if (board && (dirty || ink.length > 0 || frames.length > 0 || kit?.animating(time))) {
    dirty = false;
    compose(time);
  }
  // A still scene is drawn once, not sixty times a second.
  const moving = kit3d?.animating() ?? false;
  if (renderer && scene && camera && (dirty || frames.length > 0 || moving)) {
    dirty = false;
    try { kit3d?.update(time, delta); } catch (err) { fail(err); }
    renderer.render(scene, camera);
  }
}

window.addEventListener("resize", resize);
Object.assign(window, { __canvas: add, __look: look, __prepare: prepare });
requestAnimationFrame(tick);
