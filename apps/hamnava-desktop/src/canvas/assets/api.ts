// What element code sees as `kit`: the core parts from kit.ts plus every 2D asset's builder.
// Kept apart from kit.ts so kit.ts never imports the assets (which import kit.ts).
import { type Kit, kitApi } from "../kit";
import { camel } from "./card";
import { ASSETS_2D } from "./registry";

/** The kit's parts and the asset builders, bound to `kit`. An asset may not shadow a core part. */
export function assetKitApi(kit: Kit): Record<string, unknown> {
  const core = kitApi(kit);
  const extra: Record<string, unknown> = {};
  for (const asset of ASSETS_2D) {
    const name = camel(asset.card.id);
    if (name in core || name in extra) throw new Error(`asset ${asset.card.id} clashes with kit.${name}`);
    extra[name] = (...args: unknown[]) => asset.build(kit, ...args);
  }
  return Object.freeze({ ...core, ...extra });
}
