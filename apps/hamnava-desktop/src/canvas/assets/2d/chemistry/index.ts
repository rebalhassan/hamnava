// The chemistry domain's 2D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset2d } from "../../asset";
import { asset as atom } from "./atom";
import { asset as molecule } from "./molecule";
import { asset as phScale } from "./ph-scale";
import { asset as reaction } from "./reaction";

export const ASSETS: readonly Asset2d[] = [atom, molecule, reaction, phScale];
