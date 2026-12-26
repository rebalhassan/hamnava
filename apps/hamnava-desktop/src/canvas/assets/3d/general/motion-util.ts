// Shared by the motion builders (orbit, follow, oscillator, ...). kit3d re-applies every part's `base`
// position and `rest` rotation each frame, so a motion that moves a part must write those, not obj.position.
import * as THREE from "three";
import type { Kit3D, Live, Part } from "../../../kit3d/kit3d";

/** A part's state: where it rests (base, in its parent's frame) and its resting turn (rest). */
export type PartState = Part;

/** The part `id` (throws kit3d's own "no part" error with suggestions). */
export function partState(kit: Kit3D, id: unknown): PartState {
  return kit.part(String(id));
}

/** A point given in the model's frame (what `at` uses), turned into the part's parent frame. */
export function toParentFrame(kit: Kit3D, p: PartState, v: THREE.Vector3): THREE.Vector3 {
  if (!p.parent) return v.clone();
  const parent = kit.get(p.parent);
  parent.updateWorldMatrix(true, false);
  return parent.worldToLocal(kit.root.localToWorld(v.clone()));
}

/** Where `ref` (a part id, "id.anchor" or [x, y, z]) is, in the model's frame. */
export function modelPoint(kit: Kit3D, ref: string | [number, number, number]): THREE.Vector3 {
  return kit.root.worldToLocal(kit.anchor(ref));
}

export const isVec3 = (v: unknown): v is [number, number, number] => Array.isArray(v) && v.length === 3 && v.every((n) => typeof n === "number" && Number.isFinite(n));

export const AXIS: Record<string, THREE.Vector3> = { x: new THREE.Vector3(1, 0, 0), y: new THREE.Vector3(0, 1, 0), z: new THREE.Vector3(0, 0, 1) };

/** An axis name, checked. */
export function axisOf(name: string, value: unknown, fallback: "x" | "y" | "z"): THREE.Vector3 {
  const a = value === undefined ? fallback : value;
  if (typeof a !== "string" || !(a in AXIS)) throw new Error(`${name} axis must be "x", "y" or "z": send one of those`);
  return AXIS[a];
}

/** A number that may be a slider name, which must be finite (and positive when asked). */
export function num(kit: Kit3D, name: string, v: Live | undefined, fallback: number, positive = false): number {
  const x = kit.value(v, fallback);
  if (!Number.isFinite(x) || (positive && !(x > 0))) throw new Error(`${name} must be ${positive ? "a positive " : "a "}number (or a slider name): send a number`);
  return x;
}
