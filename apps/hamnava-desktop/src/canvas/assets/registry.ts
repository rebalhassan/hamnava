// Every asset card, in one list. Add a card here when you add an asset; catalog.test.ts regenerates catalog.json.
// Phase 1 cards describe parts built into kit.ts; the domain lists below bring their own builders.
import type { Asset2d } from "./asset";
import { CARDS_3D } from "./registry3d";
import type { AssetCard } from "./card";
import { card as block3d } from "./2d/general/block3d";
import { card as compare } from "./2d/general/compare";
import { card as cycle } from "./2d/general/cycle";
import { card as hub } from "./2d/general/hub";
import { card as layers } from "./2d/general/layers";
import { card as stack } from "./2d/general/stack";
import { card as steps } from "./2d/general/steps";
import { card as axes3d } from "./2d/math/axes3d";
import { card as plot } from "./2d/math/plot";
import { card as charge } from "./2d/physics/charge";
import { card as wave } from "./2d/physics/wave";
import { ASSETS as biology } from "./2d/biology";
import { ASSETS as chemistry } from "./2d/chemistry";
import { ASSETS as computing } from "./2d/computing";
import { ASSETS as earth } from "./2d/earth";
import { ASSETS as economics } from "./2d/economics";
import { ASSETS as electronics } from "./2d/electronics";
import { ASSETS as math } from "./2d/math";
import { ASSETS as space } from "./2d/space";

/** 2D assets that bring their own builder, exposed on the kit by their card's call name. */
export const ASSETS_2D: readonly Asset2d[] = [...biology, ...chemistry, ...electronics, ...computing, ...earth, ...space, ...math, ...economics];

export const CARDS: readonly AssetCard[] = [steps, cycle, compare, hub, stack, layers, block3d, wave, charge, plot, axes3d, ...ASSETS_2D.map((a) => a.card), ...CARDS_3D];
