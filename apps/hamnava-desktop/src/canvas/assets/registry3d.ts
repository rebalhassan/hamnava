// Every 3D asset, by domain, plus the cards for kit3d's core calls. registry.ts adds them to CARDS.
// Kept apart from registry.ts so 2D and 3D work can add assets without touching the same lines.
import type { Asset3d } from "./asset3d";
import type { AssetCard } from "./card";
import { CORE_3D } from "./3d/core";
import { ASSETS as biology } from "./3d/biology";
import { ASSETS as chemistry } from "./3d/chemistry";
import { ASSETS as earth } from "./3d/earth";
import { ASSETS as general } from "./3d/general";
import { ASSETS as math } from "./3d/math";
import { ASSETS as mechanics } from "./3d/mechanics";
import { ASSETS as physics } from "./3d/physics";
import { ASSETS as space } from "./3d/space";

/** 3D assets that bring their own builder, exposed on kit3d by their card's call name. */
export const ASSETS_3D: readonly Asset3d[] = [...general, ...mechanics, ...physics, ...biology, ...chemistry, ...earth, ...space, ...math];

/** Every 3D card: kit3d's core calls (built into kit3d.ts) and the assets. */
export const CARDS_3D: readonly AssetCard[] = [...CORE_3D, ...ASSETS_3D.map((a) => a.card)];
