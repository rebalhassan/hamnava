// A 3D asset module: its card plus the builder the model calls as kit3d.<camelCase id>.
// Builders live beside their cards (assets/3d/<domain>/<id>.ts) so kit3d grows without kit3d.ts growing.
import type { Kit3D } from "../kit3d/kit3d";
import type { AssetCard } from "./card";

/** One 3D asset: the card the model reads and the function its call runs. */
export interface Asset3d {
  card: AssetCard;
  /**
   * Runs `kit3d.<id>(...args)`; returns the new part's id (or a scene's ids). Builders check their own
   * arguments and throw an Error that says what to send instead. Geometry is in metres, Y up.
   * Every mesh must be a closed solid unless it sets `mesh.userData.open = true` (a surface, a ribbon).
   */
  // any, not unknown, so builders can declare typed parameters.
  build: (kit: Kit3D, ...args: any[]) => string | string[];
  /** More element code to render in the gallery and test: parameter extremes and other telling cases. */
  gallery?: string[];
}
