// A membrane: a double-walled closed shell (outer and inner ellipsoid, one solid with a cavity) for cell
// membranes, nuclear envelopes and eggshells. Marked x-ray so it turns to glass with the cutaway.
import * as THREE from "three";
import { mergeGeometries, mergeVertices } from "three/addons/utils/BufferGeometryUtils.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

const W = 64, H = 40; // sphere segments around and from pole to pole

function wall(radii: Vec3, flip: boolean): THREE.BufferGeometry {
  const g = new THREE.SphereGeometry(1, W, H);
  g.deleteAttribute("uv"); g.deleteAttribute("normal");
  g.scale(...radii);
  const index = g.getIndex();
  if (flip && index) for (let i = 0; i < index.count; i += 3) { const t = index.getX(i + 1); index.setX(i + 1, index.getX(i + 2)); index.setX(i + 2, t); }
  return g;
}

function build(kit: Kit3D, o: Place & { radii?: number | Vec3; radius?: number | Vec3; thickness?: number } = {}): string {
  const raw = o.radii ?? o.radius ?? 0.05;
  const radii: Vec3 = typeof raw === "number" ? [raw, raw, raw] : (raw as Vec3);
  if (!Array.isArray(radii) || radii.length !== 3 || !radii.every((r) => Number.isFinite(r) && r > 0)) throw new Error("membrane radii must be one positive number, or [x, y, z] radii in metres");
  const smallest = Math.min(...radii);
  const thickness = kit.value(o.thickness, smallest * 0.1);
  if (!(thickness > 0) || thickness >= smallest) throw new Error(`membrane thickness must be positive and less than the smallest radius (${smallest}): send e.g. ${smallest * 0.1}`);
  const inner = radii.map((r) => r - thickness) as Vec3;
  const merged = mergeVertices(mergeGeometries([wall(radii, false), wall(inner, true)], false) as THREE.BufferGeometry, smallest * 1e-5);
  merged.computeVertexNormals();
  return kit.mesh(merged, { xray: true, ...o }, { anchors: { outer: [radii[0], 0, 0], inner: [inner[0], 0, 0] } });
}

export const asset: Asset3d = {
  card: {
    id: "membrane", mode: "3d", kind: "part", domain: "biology", call: "kit3d.membrane",
    summary: "A hollow double-walled ellipsoid shell: cell membrane, nuclear envelope, eggshell, bubble wall.",
    aliases: ["cell membrane", "nuclear envelope", "eggshell", "hollow shell", "cell wall", "vesicle"],
    answers: ["show a cell membrane around the cytoplasm", "draw an egg shell cut open", "show the nuclear envelope"],
    anchors: [{ name: "outer", note: "point on the outer surface, +x side" }, { name: "inner", note: "point on the inner surface, +x side" }],
    params: [
      { name: "radii", note: "one number, or [x, y, z] outer radii, metres", default: "0.05" },
      { name: "thickness", note: "wall thickness, metres, below the smallest radius", default: "0.1 * smallest radius" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "One closed solid with an empty cavity (outer wall facing out, inner wall facing in). X-ray is on by default so it turns to glass; put parts inside it and call kit3d.cutaway to see them.",
    example: "kit3d.membrane({id: 'cell', radii: [0.06, 0.04, 0.04], thickness: 0.004, material: {preset: 'paint', color: '#e5c07b'}})",
  },
  build,
  gallery: [
    "kit3d.membrane({id: 'egg', radii: [0.03, 0.04, 0.03], thickness: 0.002, color: '#f1e6d0'}); kit3d.cutaway({a: [0, 0, 1]})",
    "kit3d.membrane({id: 'bubble', radius: 0.05, thickness: 0.0005, xray: false})",
  ],
};
