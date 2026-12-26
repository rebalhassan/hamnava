// A layered sphere: concentric closed shells, one named part per layer, all under one group. Earth's interior
// by default (inner core to crust, real radii in metres); also the Sun's layers or an onion. Opens with a cutaway.
import * as THREE from "three";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

interface Layer { name: string; r: number; color: string }

const EARTH: Layer[] = [
  { name: "inner core", r: 1.221e6, color: "#f4d35e" },
  { name: "outer core", r: 3.48e6, color: "#f08a24" },
  { name: "lower mantle", r: 5.701e6, color: "#c0392b" },
  { name: "upper mantle", r: 6.336e6, color: "#e0653a" },
  { name: "crust", r: 6.371e6, color: "#7a5a43" },
];

const slug = (s: string) => s.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

function build(kit: Kit3D, o: Place & { layers?: Layer[]; cut?: boolean } = {}): string {
  const layers = (o.layers ?? EARTH).map((l) => ({ ...l, r: kit.value(l?.r, NaN) }));
  if (!Array.isArray(layers) || layers.length === 0 || layers.length > 16) throw new Error("layeredSphere layers: 1 to 16 of {name, r, color} from the centre outward");
  layers.forEach((l, i) => {
    if (typeof l.name !== "string" || !slug(l.name)) throw new Error(`layeredSphere layer ${i} needs a name: send {name: 'core', r: 1000, color: '#c0392b'}`);
    if (!(l.r > 0) || !Number.isFinite(l.r)) throw new Error(`layeredSphere layer "${l.name}" needs r: a positive radius in metres`);
    if (i > 0 && !(l.r > layers[i - 1].r)) throw new Error(`layeredSphere layers must go from the centre outward with growing r: "${l.name}" is not bigger than "${layers[i - 1].name}"`);
  });
  const anchors: Record<string, Vec3> = {};
  layers.forEach((l, i) => { anchors[slug(l.name)] = [(l.r + (i > 0 ? layers[i - 1].r : 0)) / 2, 0, 0]; }); // mid-layer, on the cut plane
  const id = kit.group({ ...o, anchors: { ...anchors, ...o.anchors } });
  layers.forEach((l) => {
    kit.mesh(new THREE.SphereGeometry(l.r, 64, 40), { id: `${id}-${slug(l.name)}`, parent: id, material: { preset: "paint", color: l.color, roughness: 0.8 } });
  });
  if (o.cut ?? true) kit.cutaway({ a: [0, 0, 1] });
  return id;
}

export const asset: Asset3d = {
  card: {
    id: "layered-sphere", mode: "3d", kind: "part", domain: "earth", call: "kit3d.layeredSphere",
    summary: "Concentric solid shells: Earth's interior by default; the Sun's layers or an onion with your own.",
    aliases: ["earth interior", "core mantle crust", "earth layers", "onion", "sun layers", "cross section of a planet"],
    answers: ["show the layers inside the Earth", "cut a planet in half to show its core", "draw the layers of the Sun"],
    anchors: [{ name: "inner-core", note: "one anchor per layer, named after it (spaces become dashes), mid-layer on the cut plane" }],
    params: [
      { name: "layers", note: "[{name, r, color}, ...] from the centre outward, r in metres", default: "Earth: inner core 1221 km to crust 6371 km" },
      { name: "cut", note: "remove the front half with a cutaway to show the inside", default: "true" },
      { name: "id, at, rotate, parent, anchors", note: "placement of the group; layer parts are named <id>-<layer>, e.g. earth-crust" },
    ],
    facts: "Returns a group id; each layer is a closed sphere part named <id>-<layer name> for labels. Real Earth radii: inner core 1221 km, outer core 3480 km, lower mantle to 5701 km, upper mantle to 6336 km, crust to 6371 km.",
    example: "kit3d.layeredSphere({id: 'earth'}); kit3d.label('crust', 'earth.crust')",
  },
  build,
  gallery: [
    "kit3d.layeredSphere({id: 'onion', layers: [{name: 'heart', r: 0.02, color: '#f4d35e'}, {name: 'flesh', r: 0.05, color: '#e8e4c9'}, {name: 'skin', r: 0.06, color: '#8e44ad'}]})",
    "kit3d.layeredSphere({id: 'sun', cut: false, layers: [{name: 'core', r: 1.7e8, color: '#fff2a8'}, {name: 'radiative zone', r: 4.9e8, color: '#ffc23a'}, {name: 'convection zone', r: 6.9e8, color: '#ff7a1a'}]})",
  ],
};
