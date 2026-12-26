// Types for the vendored machine-skill kit (lab-kit.js). Only what kit3d uses is declared.
import * as THREE from "three";

export { THREE };

type Vec3 = [number, number, number];
type Geo = THREE.BufferGeometry;

export const clamp: (x: number, a?: number, b?: number) => number;
export const lerp: (a: number, b: number, t: number) => number;
export const smoothstep: (a: number, b: number, x: number) => number;
export const ease: Record<"lin" | "io" | "in" | "out" | "expo" | "back", (t: number) => number>;
/** First-order lag of `v` toward `target` with time constant `tau` seconds. */
export const approach: (v: number, target: number, tau: number, dt: number) => number;
export function table(xs: number[], ys: number[], x: number): number;
export function rk4(f: (t: number, y: number[]) => number[], t: number, y: number[], h: number): number[];
export function fmt(v: number, digits?: number): string;
export function rng(seed?: number): () => number;
export function blackbody(kelvin: number): THREE.Color;

export type Finish = "turned" | "brushed" | "cast" | "smudge" | "knurl" | null;
/** Any MeshPhysicalMaterial field, a colour as [r, g, b] (linear) or a CSS colour, plus kit extras. */
export interface MatOptions {
  color?: Vec3 | string | number;
  emissive?: Vec3 | string | number;
  finish?: Finish;
  rep?: [number, number];
  cap?: Vec3 | string | number;
  noCap?: boolean;
  capRough?: number;
  [field: string]: unknown;
}
export type MatPreset = (o?: MatOptions) => THREE.MeshPhysicalMaterial;
export const MAT: Record<
  | "steel" | "steelDark" | "stainless" | "chrome" | "aluminium" | "aluminiumMachined" | "anodised"
  | "titanium" | "inconel" | "copper" | "brass" | "gold" | "bluedSteel" | "castIron" | "paint" | "satin"
  | "plastic" | "rubber" | "ceramic" | "carbon" | "glass" | "sapphire" | "ruby" | "enamel" | "fluid" | "glow",
  MatPreset
>;
export function mat(o: MatOptions): THREE.MeshPhysicalMaterial;
export function heatGlow(m: THREE.MeshPhysicalMaterial, kelvin?: number): THREE.MeshPhysicalMaterial;
export function setCaps(style: "red" | "metal" | "mixed", color?: Vec3 | string | number): void;

export interface BladeOptions {
  r0?: number; r1?: number; chord?: number | [number, number]; thick?: number | [number, number];
  camber?: number | [number, number]; twist?: number; pitch?: number; sweep?: number; lean?: number;
}
export const GEO: {
  lathe(pts: [number, number][], seg?: number, o?: { crease?: number; phi0?: number; phiLen?: number }): Geo;
  shell(pts: [number, number][], t: number, seg?: number, inward?: boolean): Geo;
  tube(rOut: number, rIn: number, h: number, seg?: number, y0?: number): Geo;
  disc(r: number, h: number, ch?: number, seg?: number, rIn?: number): Geo;
  rbox(w: number, h: number, d: number, r?: number, s?: number): Geo;
  gear(o?: { teeth?: number; module?: number; width?: number; bore?: number; helix?: number; rim?: number; spokes?: number }): Geo;
  blade(o?: BladeOptions): Geo;
  rotor(o?: BladeOptions & { count?: number; axis?: "x" | "y" | "z"; phase?: number }): Geo;
  volume(geo: Geo): { V: number; centroid: THREE.Vector3 };
  ring(geo: Geo, n: number, axis?: "x" | "y" | "z", phase?: number): Geo;
  merge(list: Geo[]): Geo;
  pipe(points: Vec3[], r: number, o?: { seg?: number; radial?: number; tension?: number }): Geo;
  bolts(n: number, R: number, size: number, h: number, o?: { y?: number; socket?: boolean; phase?: number }): Geo;
  spring(R: number, wire: number, turns: number, len: number, seg?: number): Geo;
  extrude(shape: THREE.Shape, depth: number, bevel?: number): Geo;
};

export function studioEnvironment(renderer: THREE.WebGLRenderer, theme: "paper" | "night"): THREE.Texture;
export const CUT: { a: { value: THREE.Vector4 }; b: { value: THREE.Vector4 }; proj: { value: THREE.Matrix4 }; hatch: { value: number } };
export const LAB_PLANES: [THREE.Plane, THREE.Plane];
export const CAPS: { style: "red" | "metal" | "mixed"; red: THREE.Color };
