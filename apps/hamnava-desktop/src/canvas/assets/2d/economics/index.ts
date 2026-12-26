// The economics domain's 2D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset2d } from "../../asset";
import { asset as circularFlow } from "./circular-flow";
import { asset as costCurves } from "./cost-curves";
import { asset as ppf } from "./ppf";
import { asset as supplyDemand } from "./supply-demand";

export const ASSETS: readonly Asset2d[] = [supplyDemand, ppf, costCurves, circularFlow];
