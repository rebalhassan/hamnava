// The mechanics domain's 3D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset3d } from "../../asset3d";
import { asset as fourStrokeEngine } from "./four-stroke-engine";

export const ASSETS: readonly Asset3d[] = [fourStrokeEngine];
