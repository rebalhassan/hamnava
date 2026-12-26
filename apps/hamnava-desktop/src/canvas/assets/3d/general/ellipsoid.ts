// An ellipsoid: a sphere stretched by its three radii (an egg, a planet with an oblate shape, a rugby ball).
// Built from a unit SphereGeometry scaled per axis, so it is a closed solid; equal radii make a sphere.
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

function build(kit: Kit3D, o: Place & { radii?: Vec3 } = {}): string {
  const radii = o.radii;
  if (!Array.isArray(radii) || radii.length !== 3 || !radii.every((r) => Number.isFinite(r) && r > 0)) {
    throw new Error("ellipsoid needs radii: [x, y, z], three positive radii in metres");
  }
  const geo = new THREE.SphereGeometry(1, 64, 32).scale(radii[0], radii[1], radii[2]);
  return kit.mesh(geo, o);
}

export const asset: Asset3d = {
  card: {
    id: "ellipsoid", mode: "3d", kind: "part", domain: "general", call: "kit3d.ellipsoid",
    summary: "A sphere stretched by three radii: an egg, a rugby ball, an oblate planet or a squashed bead.",
    aliases: ["egg", "spheroid", "oblate sphere", "rugby ball", "stretched sphere", "ovoid"],
    answers: ["show an egg-shaped body", "draw a flattened planet", "make a stretched ball"],
    anchors: [{ name: "top", note: "the pole at +y" }, { name: "bottom", note: "the pole at -y" }],
    params: [
      { name: "radii", note: "[x, y, z] semi-axes in metres; equal radii make a sphere" },
      { name: "id, at, rotate, parent, material, color, explode, xray, anchors", note: "placement: metres, degrees, a material preset name" },
    ],
    facts: "A closed solid at real size in metres. Equal radii make a sphere; the three radii are the half-lengths along x, y and z.",
    example: "kit3d.ellipsoid({id: 'egg', radii: [0.03, 0.045, 0.03], material: {preset: 'paint', color: '#e8d9b5'}})",
  },
  build,
  gallery: [
    "kit3d.ellipsoid({id: 'ball', radii: [0.05, 0.05, 0.05]})",
    "kit3d.ellipsoid({id: 'disc', radii: [0.1, 0.02, 0.1]})",
  ],
};
