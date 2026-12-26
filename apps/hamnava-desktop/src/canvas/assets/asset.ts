// A 2D asset module: its card plus the builder the model calls as kit.<camelCase id>.
// Builders live beside their cards (assets/2d/<domain>/<id>.ts) so the kit grows without kit.ts growing.
import type { Kit } from "../kit";
import type { AssetCard } from "./card";

/** One 2D asset: the card the model reads and the function its call runs. */
export interface Asset2d {
  card: AssetCard;
  /** Runs `kit.<id>(...args)` on `kit`; returns the new part's id, or a board's ids. */
  // The model passes anything; each builder checks its own arguments and throws a helpful Error.
  // (any, not unknown, so builders can declare typed parameters.)
  build: (kit: Kit, ...args: any[]) => string | string[];
  /** More element code to render in the gallery and test: the parameter extremes and other telling cases. */
  gallery?: string[];
}
