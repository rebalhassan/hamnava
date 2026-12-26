// Material presets beyond machine-skill's 26 metals and finishes: organic, earth, water and light.
// Each is a function like MAT's: it takes the same options (color, finish, ...) and returns a material,
// usually by calling mat() from the vendored kit with values for that substance. kit3d.material() looks
// names up in MAT first, then here; a name may not appear in both (kit3d.test.ts checks).
import * as THREE from "three";
import { mat } from "./vendor/lab-kit.js";
import type { MatOptions } from "./vendor/lab-kit.js";

/** Extra presets by name, used as kit3d material: "<name>" or {preset: "<name>", color}. */
export const PRESETS: Record<string, (o?: MatOptions) => THREE.Material> = {
  // soft flesh with a faint sheen and a thin wet coat
  tissue: (o) => mat({ color: o?.color ?? [0.72, 0.36, 0.33], metalness: 0, roughness: 0.6, sheen: 0.4, sheenRoughness: 0.5, clearcoat: 0.15, clearcoatRoughness: 0.4, finish: null, ...o }),
  // pale translucent lipid bilayer sheet
  membrane: (o) => mat({ color: o?.color ?? [0.9, 0.88, 0.8], metalness: 0, roughness: 0.15, transmission: 0.5, thickness: 0.01, ior: 1.45, transparent: true, finish: null, noCap: true, ...o }),
  // deep red and wet
  blood: (o) => mat({ color: o?.color ?? [0.42, 0.02, 0.03], metalness: 0, roughness: 0.08, clearcoat: 1, clearcoatRoughness: 0.03, finish: null, ...o }),
  // matte ivory with a porous surface
  bone: (o) => mat({ color: o?.color ?? [0.78, 0.74, 0.62], metalness: 0, roughness: 0.7, finish: 'cast', ...o }),
  // leaf green with a little sheen
  foliage: (o) => mat({ color: o?.color ?? [0.12, 0.38, 0.06], metalness: 0, roughness: 0.5, sheen: 0.3, sheenRoughness: 0.4, finish: null, ...o }),
  // grey-brown weathered stone
  rock: (o) => mat({ color: o?.color ?? [0.22, 0.2, 0.18], metalness: 0, roughness: 0.9, finish: 'cast', ...o }),
  // dark, dry, fully matte earth
  soil: (o) => mat({ color: o?.color ?? [0.07, 0.04, 0.02], metalness: 0, roughness: 1, finish: 'cast', ...o }),
  // clear water: IOR of water, faint blue tint through the volume
  water: (o) => mat({ color: o?.color ?? [1, 1, 1], metalness: 0, roughness: 0.05, transmission: 1, thickness: 0.05, ior: 1.333, attenuationColor: new THREE.Color(0.6, 0.85, 1), attenuationDistance: 0.5, transparent: true, finish: null, noCap: true, ...o }),
  // pale cyan clear ice
  ice: (o) => mat({ color: o?.color ?? [0.8, 0.94, 0.98], metalness: 0, roughness: 0.15, transmission: 0.9, thickness: 0.05, ior: 1.31, transparent: true, finish: null, noCap: true, ...o }),
  // self-lit warm white; emissive follows the colour option
  star: (o) => mat({ color: [0, 0, 0], emissive: o?.color ?? [1, 0.93, 0.75], emissiveIntensity: 3, metalness: 0, roughness: 1, finish: null, ...o }),
};
