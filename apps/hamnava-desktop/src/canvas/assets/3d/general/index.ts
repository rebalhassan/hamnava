// The general domain's 3D assets: kit3d's building blocks beyond machine-skill's (shapes, science
// structures, terrain and planets, motions). Add each new asset module here; registry.ts picks the list up.
// One block per group (its imports go just above its list), so groups built in parallel do not edit the same lines.
import type { Asset3d } from "../../asset3d";

// --- reference builders: capsule (a wrapper on lathe) and sweep (its own closed mesh)
import { asset as capsule } from "./capsule";
import { asset as sweep } from "./sweep";
const REFERENCE: Asset3d[] = [capsule, sweep];

// --- k3/easy: ellipsoid, torus, grid3d, arrow3d, orbitRing, helix, doubleHelix, surface, heightfield, wavySurface
import { asset as ellipsoid } from "./ellipsoid";
import { asset as torus } from "./torus";
import { asset as grid3d } from "./grid3d";
import { asset as arrow3d } from "./arrow3d";
import { asset as orbitRing } from "./orbit-ring";
import { asset as helix } from "./helix";
import { asset as doubleHelix } from "./double-helix";
import { asset as surface } from "./surface";
import { asset as heightfield } from "./heightfield";
import { asset as wavySurface } from "./wavy-surface";
const EASY: Asset3d[] = [ellipsoid, torus, grid3d, arrow3d, orbitRing, helix, doubleHelix, surface, heightfield, wavySurface];

// --- k3/organic: blob, membrane, displace, branch, planet, layeredSphere
import { asset as blob } from "./blob";
import { asset as membrane } from "./membrane";
import { asset as displace } from "./displace";
import { asset as branch } from "./branch";
import { asset as planet } from "./planet";
import { asset as layeredSphere } from "./layered-sphere";
const ORGANIC: Asset3d[] = [blob, membrane, displace, branch, planet, layeredSphere];

// --- k3/science: ribbon, ballStick, lattice, fieldLines, electronCloud
import { asset as ribbon } from "./ribbon";
import { asset as ballStick } from "./ball-stick";
import { asset as lattice } from "./lattice";
import { asset as fieldLines } from "./field-lines";
import { asset as electronCloud } from "./electron-cloud";
const SCIENCE: Asset3d[] = [ribbon, ballStick, lattice, fieldLines, electronCloud];

// --- k3/motion: orbit, pulse, waveMotion, follow, morph, oscillator
import { asset as orbit } from "./orbit";
import { asset as pulse } from "./pulse";
import { asset as waveMotion } from "./wave-motion";
import { asset as follow } from "./follow";
import { asset as morph } from "./morph";
import { asset as oscillator } from "./oscillator";
const MOTION: Asset3d[] = [orbit, pulse, waveMotion, follow, morph, oscillator];

export const ASSETS: readonly Asset3d[] = [...REFERENCE, ...EASY, ...ORGANIC, ...SCIENCE, ...MOTION];
