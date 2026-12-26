// A planet: a sphere at real size with a procedural canvas texture (banded gas giants, continents, craters, a
// glowing sun), optional tilted rings (a closed flat annulus solid) and an optional atmosphere glow shell.
// Without a canvas (tests) the texture is skipped and the plain base colour is used.
import * as THREE from "three";
import { GEO, rng } from "../../../kit3d/vendor/lab-kit.js";
import type { Kit3D, Place, Vec3 } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";

type Kind = "gas" | "rock" | "earth" | "moon" | "star";
interface Body { radius: number; tilt: number; color: string; colors: string[]; kind: Kind; bands: number; ring?: [number, number]; air?: string }

/** Radius in metres, axial tilt in degrees, base colour, texture palette; rings in metres for saturn. */
const BODIES: Record<string, Body> = {
  mercury: { radius: 2.4397e6, tilt: 0.03, color: "#8c8782", colors: ["#6f6a66", "#a39d97"], kind: "moon", bands: 0 },
  venus: { radius: 6.0518e6, tilt: 177.4, color: "#e3c58b", colors: ["#d9b877", "#f0dcae"], kind: "gas", bands: 6, air: "#f3d9a0" },
  earth: { radius: 6.371e6, tilt: 23.44, color: "#2d6cdf", colors: ["#1f5fbf", "#3f8f3f", "#8a7a4a"], kind: "earth", bands: 0, air: "#6fa8ff" },
  moon: { radius: 1.7374e6, tilt: 6.68, color: "#a5a29d", colors: ["#7c7a77", "#c3c0bb"], kind: "moon", bands: 0 },
  mars: { radius: 3.3895e6, tilt: 25.19, color: "#b5532f", colors: ["#a2472a", "#c9764a", "#6e3a26"], kind: "rock", bands: 0, air: "#e8a47a" },
  jupiter: { radius: 6.9911e7, tilt: 3.13, color: "#c9a27a", colors: ["#e8d4b8", "#c58b5c", "#a8704a", "#f2e6d2"], kind: "gas", bands: 14 },
  saturn: { radius: 5.8232e7, tilt: 26.73, color: "#dcc78f", colors: ["#e8d9a8", "#cdb678", "#f3e8c4"], kind: "gas", bands: 10, ring: [7.45e7, 1.368e8] },
  uranus: { radius: 2.5362e7, tilt: 97.77, color: "#9fd9dc", colors: ["#8fd0d6", "#b0e2e4"], kind: "gas", bands: 4 },
  neptune: { radius: 2.4622e7, tilt: 28.32, color: "#3f66d6", colors: ["#3558c4", "#5b82ea"], kind: "gas", bands: 6 },
  sun: { radius: 6.957e8, tilt: 7.25, color: "#ffb43a", colors: ["#ff9a1f", "#ffd25a", "#ff7b12"], kind: "star", bands: 0 },
};

function noise2(seed: number) {
  const r = rng(seed), N = 64, g = Float32Array.from({ length: N * N }, () => r());
  const at = (i: number, j: number) => g[(((i % N) + N) % N) + N * (((j % N) + N) % N)];
  const sm = (t: number) => t * t * (3 - 2 * t);
  return (x: number, y: number) => {
    const i = Math.floor(x), j = Math.floor(y), u = sm(x - i), v = sm(y - j);
    return (at(i, j) * (1 - u) + at(i + 1, j) * u) * (1 - v) + (at(i, j + 1) * (1 - u) + at(i + 1, j + 1) * u) * v;
  };
}

/** An equirectangular canvas texture, or null when there is no canvas (jsdom). */
function texture(b: Body, bands: number, seed: number): THREE.CanvasTexture | null {
  if (typeof document === "undefined") return null;
  const canvas = document.createElement("canvas");
  canvas.width = 512; canvas.height = 256;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  const img = ctx.createImageData(512, 256), n = noise2(seed), cols = b.colors.map((c) => new THREE.Color(c));
  const mix = (t: number) => { // a position along the palette, 0..1
    const f = Math.min(Math.max(t, 0), 0.9999) * (cols.length - 1), i = Math.floor(f);
    return cols[i].clone().lerp(cols[i + 1], f - i);
  };
  const out = new THREE.Color();
  for (let y = 0; y < 256; y++) for (let x = 0; x < 512; x++) {
    const lat = (y / 255 - 0.5) * 2; // -1 south .. 1 north
    const u = x / 512 * 8, v = y / 256 * 8;
    const fine = n(u * 2, v * 2) * 0.5 + n(u * 4, v * 4) * 0.25;
    if (b.kind === "gas") {
      const wob = (n(u * 0.7, v * 3) - 0.5) * 0.5;
      const band = 0.5 + 0.5 * Math.sin((lat + wob * 0.15) * Math.PI * bands) + (fine - 0.375) * 0.5;
      out.copy(mix(band));
    } else if (b.kind === "earth") {
      const land = n(u * 0.6, v * 0.6) * 0.65 + fine * 0.35;
      if (Math.abs(lat) > 0.88) out.set("#f2f6fa");
      else if (land > 0.52) out.copy(mix(0.5 + (land - 0.52) * 3 + (Math.abs(lat) < 0.3 ? 0 : -0.1))).lerp(cols[1], 0.4);
      else out.copy(cols[0]).multiplyScalar(0.75 + fine * 0.5);
    } else if (b.kind === "star") {
      out.copy(mix(fine * 1.6)).multiplyScalar(0.85 + n(u * 6, v * 6) * 0.3);
    } else {
      const k = fine * 1.3 + (b.kind === "rock" ? (n(u * 0.5, v * 0.5) - 0.5) * 0.6 : 0);
      out.copy(mix(k));
      if (b.kind === "rock" && Math.abs(lat) > 0.9) out.set("#f1f1f1");
    }
    const o = (y * 512 + x) * 4;
    img.data[o] = out.r * 255; img.data[o + 1] = out.g * 255; img.data[o + 2] = out.b * 255; img.data[o + 3] = 255;
  }
  ctx.putImageData(img, 0, 0);
  if (b.kind === "moon") { // craters: a dark pit with a light rim
    const r = rng(seed + 5);
    for (let i = 0; i < 90; i++) {
      const cx = r() * 512, cy = r() * 256, rad = 2 + r() * r() * 16;
      ctx.beginPath(); ctx.arc(cx, cy, rad, 0, Math.PI * 2); ctx.fillStyle = "rgba(40,40,40,0.35)"; ctx.fill();
      ctx.lineWidth = 1; ctx.strokeStyle = "rgba(235,235,235,0.35)"; ctx.stroke();
    }
  }
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}

function build(kit: Kit3D, o: Place & { name?: string; radius?: number; bands?: number; rings?: boolean; atmosphere?: boolean; tilt?: number } = {}): string {
  const name = String(o.name ?? "earth").toLowerCase();
  const body = BODIES[name];
  if (!body) throw new Error(`planet name "${name}" is unknown: send one of ${Object.keys(BODIES).join(", ")}`);
  const radius = kit.value(o.radius, body.radius);
  if (!(radius > 0) || !Number.isFinite(radius)) throw new Error("planet radius must be positive metres: leave it out for the real size");
  const bands = Math.round(kit.value(o.bands, body.bands));
  if (!(bands >= 0 && bands <= 60)) throw new Error("planet bands must be 0 to 60 stripes: send e.g. 12 for a gas giant");
  const tilt = kit.value(o.tilt, body.tilt) * Math.PI / 180, scale = radius / body.radius;
  const group = new THREE.Group();

  const tex = texture(body, bands, name.length * 131 + name.charCodeAt(0));
  const star = body.kind === "star";
  const material = new THREE.MeshStandardMaterial({
    color: tex ? (star ? "#000000" : "#ffffff") : (star ? "#000000" : body.color), map: star ? null : tex, roughness: 0.92, metalness: 0,
    emissive: star ? new THREE.Color(tex ? "#ffffff" : body.color) : new THREE.Color("#000000"), emissiveMap: star ? tex : null, emissiveIntensity: star ? 1.1 : 0,
  });
  const sphere = new THREE.Mesh(new THREE.SphereGeometry(radius, 96, 48), material);
  sphere.name = "surface";
  sphere.castShadow = sphere.receiveShadow = !star;
  group.add(sphere);

  const wantRings = o.rings ?? Boolean(body.ring);
  if (wantRings) {
    const [inner, outer] = body.ring ? [body.ring[0] * scale, body.ring[1] * scale] : [radius * 1.3, radius * 2.2];
    const ring = new THREE.Mesh(GEO.disc(outer, outer * 0.0015, undefined, 128, inner), new THREE.MeshStandardMaterial({ color: "#cdb98a", roughness: 0.85, metalness: 0, transparent: true, opacity: 0.85 }));
    ring.name = "rings"; ring.castShadow = ring.receiveShadow = true;
    group.add(ring);
  }
  if (o.atmosphere ?? Boolean(body.air)) {
    const glow = new THREE.Mesh(new THREE.SphereGeometry(radius * 1.03, 64, 32), new THREE.MeshBasicMaterial({
      color: body.air ?? "#9ec8ff", side: THREE.BackSide, transparent: true, opacity: 0.28, blending: THREE.AdditiveBlending, depthWrite: false,
    }));
    glow.name = "atmosphere"; glow.userData.fx = true;
    group.add(glow);
  }
  group.rotation.z = tilt; // axial tilt: spin axis leans from +y toward -x
  const lean = (v: Vec3): Vec3 => new THREE.Vector3(...v).applyEuler(new THREE.Euler(0, 0, tilt)).toArray() as Vec3;
  // The tilt lives on the group's inner frame via a wrapper so that the user's rotate still works.
  const wrap = new THREE.Group();
  wrap.add(group);
  return kit.add(wrap, o, { anchors: { north: lean([0, radius, 0]), south: lean([0, -radius, 0]), equator: lean([radius, 0, 0]) } });
}

export const asset: Asset3d = {
  card: {
    id: "planet", mode: "3d", kind: "part", domain: "space", call: "kit3d.planet",
    summary: "A textured planet, moon or sun at real size, with optional tilted rings and an atmosphere glow.",
    aliases: ["earth", "jupiter", "saturn", "mars", "moon", "sun", "gas giant"],
    answers: ["show Saturn with its rings", "draw the Earth with its axial tilt", "compare the planets of the solar system"],
    anchors: [{ name: "north", note: "north pole, leaning with the axial tilt" }, { name: "south", note: "south pole" }, { name: "equator", note: "point on the equator" }],
    params: [
      { name: "name", note: "mercury..neptune, moon, sun", default: "earth" },
      { name: "radius", note: "metres; default real (Earth 6.371e6)", default: "real" },
      { name: "bands", note: "latitude stripes on gas giants", range: [0, 60], default: "per planet" },
      { name: "rings", note: "true adds rings", default: "saturn only" },
      { name: "atmosphere", note: "glow shell", default: "earth, venus, mars" },
      { name: "tilt", note: "axial tilt in degrees", default: "real" },
      { name: "id, at, rotate, parent, explode, anchors", note: "placement, metres" },
    ],
    facts: "Real radius and axial tilt per body. Rings are a thin closed solid in the equator plane; the atmosphere is a larger transparent shell.",
    example: "kit3d.planet({id: 'saturn', name: 'saturn'})",
  },
  build,
  gallery: [
    "kit3d.planet({id: 'earth', name: 'earth'})",
    "kit3d.planet({id: 'sun', name: 'sun', radius: 1})",
    "kit3d.planet({id: 'ringed', name: 'uranus', rings: true, atmosphere: true, radius: 1})",
  ],
};
