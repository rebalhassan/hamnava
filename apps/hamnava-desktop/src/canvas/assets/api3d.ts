// What element code sees as `kit3d`: the core from kit3d.ts plus every 3D asset's builder.
// Kept apart from kit3d.ts so kit3d.ts never imports the assets (which import kit3d.ts).
import { type Kit3D, kit3dApi, withStableId } from "../kit3d/kit3d";
import { camel } from "./card";
import { ASSETS_3D } from "./registry3d";

/** kit3d's core calls and the 3D asset builders, bound to `kit`. An asset may not shadow a core call. */
export function assetKit3dApi(kit: Kit3D): Record<string, unknown> {
  const core = kit3dApi(kit);
  const extra: Record<string, unknown> = {};
  for (const asset of ASSETS_3D) {
    const name = camel(asset.card.id);
    if (name in core || name in extra) throw new Error(`asset ${asset.card.id} clashes with kit3d.${name}`);
    // A call sent again without an id gets the same id, so it replaces its part instead of doubling it.
    extra[name] = (...args: unknown[]) => asset.build(kit, ...(asset.card.kind === "mechanism" ? args : withStableId(name, args)));
  }
  return Object.freeze({ ...core, ...extra });
}
