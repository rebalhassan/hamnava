// The electronics domain's 2D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset2d } from "../../asset";
import { asset as circuit } from "./circuit";

export const ASSETS: readonly Asset2d[] = [circuit];
