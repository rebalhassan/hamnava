// Morph: blends a part's geometry into another part's geometry (which is hidden) over a duration.
// Vertex counts must match (parts made by the same builder with the same segments): there is no resampling,
// so a mismatch throws an error that says so instead of tearing the surface.
import * as THREE from "three";
import { ease } from "../../../kit3d/vendor/lab-kit.js";
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { num, partState } from "./motion-util";

interface Morph { part: string; to: string; duration?: Live; loop?: "pingpong" | "once" }

function firstMesh(obj: THREE.Object3D): THREE.Mesh | null {
  let found: THREE.Mesh | null = null;
  obj.traverse((m) => { if (!found && m instanceof THREE.Mesh) found = m; });
  return found;
}

function build(kit: Kit3D, o: Morph): string {
  if (!o || typeof o !== "object") throw new Error("morph needs {part, to}: send e.g. {part: 'seed', to: 'flower', duration: 3}");
  const p = partState(kit, o.part), target = partState(kit, o.to);
  if (p.id === target.id) throw new Error("morph needs a different part to blend into: send to: <another part's id>");
  if (o.loop !== undefined && o.loop !== "pingpong" && o.loop !== "once") throw new Error('morph loop must be "pingpong" or "once": send one of those');
  num(kit, "morph duration", o.duration, 2, true);
  const src = firstMesh(p.obj), dst = firstMesh(target.obj);
  if (!src || !dst) throw new Error("morph works between two mesh parts: send the ids of two parts built from meshes (capsule, lathe, box, ...)");
  const a = src.geometry.getAttribute("position") as THREE.BufferAttribute, b = dst.geometry.getAttribute("position") as THREE.BufferAttribute;
  if (a.count !== b.count || (src.geometry.index?.count ?? 0) !== (dst.geometry.index?.count ?? 0)) {
    throw new Error(`morph needs matching vertex counts (${a.count} vs ${b.count}): morph between parts made with the same builder and the same segments, e.g. two capsules or two lathes with the same profile length`);
  }
  // The shape the part starts as (kept on the geometry, so sending morph again starts from the original) and
  // the target's vertices seen from the part's own frame.
  const from = ((src.geometry.userData.morphBase as Float32Array | undefined) ??= new Float32Array(a.array));
  p.obj.updateWorldMatrix(true, false); target.obj.updateWorldMatrix(true, false); dst.updateWorldMatrix(true, false);
  const toLocal = new THREE.Matrix4().copy(src.matrixWorld).invert().multiply(dst.matrixWorld);
  const goal = new Float32Array(b.count * 3), v = new THREE.Vector3();
  for (let i = 0; i < b.count; i++) { v.fromBufferAttribute(b, i).applyMatrix4(toLocal); goal.set([v.x, v.y, v.z], 3 * i); }
  target.obj.visible = false;
  let t = 0;
  return kit.drive(p.id, (_t, dt) => {
    t += dt;
    const d = num(kit, "morph duration", o.duration, 2, true), x = t / d;
    const k = ease.io(o.loop === "pingpong" ? 1 - Math.abs((x % 2) - 1) : Math.min(1, x));
    const pos = src.geometry.getAttribute("position") as THREE.BufferAttribute;
    for (let i = 0; i < pos.count * 3; i++) pos.array[i] = from[i] + (goal[i] - from[i]) * k;
    pos.needsUpdate = true;
    src.geometry.computeVertexNormals();
    src.geometry.computeBoundingSphere();
    src.geometry.computeBoundingBox();
  }, "morph");
}

export const asset: Asset3d = {
  card: {
    id: "morph", mode: "3d", kind: "mechanism", domain: "general", call: "kit3d.morph",
    summary: "Blends one part's shape into another's over time: growth, metamorphosis, a cell dividing, before and after.",
    aliases: ["transform shape", "metamorphosis", "blend shapes", "grow into", "shape change"],
    answers: ["show a tadpole becoming a frog", "how does a cell change shape", "transform one shape into another"],
    anchors: [],
    params: [
      { name: "part", note: "id of the part that changes" }, { name: "to", note: "id of the shape it becomes; that part is hidden" },
      { name: "duration", note: "seconds one way", default: "2" }, { name: "loop", note: "once (stays at the end) or pingpong (back and forth)", default: "once" },
    ],
    facts: "Both parts must come from the same builder with the same segments (same vertex count), e.g. two capsules or two lathes with equally long profiles; otherwise it throws.",
    example: "kit3d.capsule({id: 'round', radius: 0.05, length: 0.1}); kit3d.capsule({id: 'rod', radius: 0.03, length: 0.3, at: [0.3, 0, 0]}); kit3d.morph({part: 'round', to: 'rod', duration: 3, loop: 'pingpong'})",
  },
  build,
  gallery: ["kit3d.capsule({id: 'a', radius: 0.04, length: 0.08}); kit3d.capsule({id: 'b', radius: 0.06, length: 0.3}); kit3d.morph({part: 'a', to: 'b', duration: 1.5})"],
};
