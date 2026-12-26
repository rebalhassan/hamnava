// @vitest-environment jsdom
// Checks every 3D card against kit3d: its call exists, its example and gallery variants build without
// error, its anchors resolve, every mesh is a closed solid (unless marked open), and sizes stay in budget.
import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { runChunk } from "../chunk";
import { openEdges, host } from "../kit3d/kit3d.test";
import { strict } from "../nearest";
import { assetKit3dApi } from "./api3d";
import { ASSETS_3D, CARDS_3D } from "./registry3d";

/** Characters a card may take when shown in full (5 full cards fit the 6,000-character briefing). */
const CARD_BUDGET = 1000;

function build(code: string): { error: string | null; kit: ReturnType<typeof host>["kit"]; api: Record<string, unknown> } {
  const h = host({ speed: 1 });
  const api = strict(assetKit3dApi(h.kit), "kit3d part");
  const error = runChunk(code, { kit3d: api, THREE, param: () => undefined, params: { speed: 1 }, onFrame: () => undefined, state: {} });
  return { error, kit: h.kit, api };
}

const variants = (id: string): string[] => ASSETS_3D.find((a) => a.card.id === id)?.gallery ?? [];

// These loop over every 3D card, so their time grows with the catalog; the per-builder tests stay on the default limit.
describe("3D asset cards", { timeout: 30_000 }, () => {
  it("every 3D card's call exists on kit3d", () => {
    const api = assetKit3dApi(host().kit);
    for (const card of CARDS_3D) expect(api, card.call).toHaveProperty(card.call.slice("kit3d.".length));
  });

  it("every example and gallery variant builds without error", () => {
    for (const card of CARDS_3D) {
      for (const code of [card.example, ...variants(card.id)]) expect(build(code).error, `${card.id}: ${code.slice(0, 80)}`).toBeNull();
    }
  });

  it("every example's meshes are closed solids, or marked open", () => {
    for (const card of CARDS_3D) {
      const { kit } = build(card.example);
      kit.root.traverse((m) => {
        if (!(m instanceof THREE.Mesh) || m.userData.open === true) return;
        expect(openEdges(m.geometry), `${card.id}: mesh ${m.name || "(unnamed)"} has open edges`).toBe(0);
      });
    }
  });

  it("every listed anchor resolves on the part the example builds first", () => {
    for (const card of CARDS_3D.filter((c) => c.anchors.length > 0)) {
      const { kit } = build(card.example);
      const first = kit.root.children[0]?.name;
      for (const a of card.anchors) expect(() => kit.anchor(`${first}.${a.name}`), `${card.id}.${a.name}`).not.toThrow();
    }
  });

  it("an example sent twice replaces its parts instead of doubling them", () => {
    for (const card of CARDS_3D) {
      const once = build(card.example).kit.size;
      const { kit, api } = build(card.example);
      runChunk(card.example, { kit3d: api, THREE });
      expect(kit.size, card.id).toBe(once);
    }
  });

  it("every card fits its share of the briefing", () => {
    for (const card of CARDS_3D) expect(JSON.stringify(card).length, card.id).toBeLessThanOrEqual(CARD_BUDGET * 1.3);
  });
});
