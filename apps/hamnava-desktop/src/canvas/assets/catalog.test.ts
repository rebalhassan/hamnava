import { describe, expect, it } from "vitest";
import { runChunk } from "../chunk";
import { Kit } from "../kit";
import { assetKitApi as kitApi } from "./api";
import { camel, validateCard, validateSet } from "./card";
import { ASSETS_2D, CARDS } from "./registry";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// These loop over every card (2D and 3D), so their time grows with the catalog.
describe("asset cards", { timeout: 30_000 }, () => {
  it("every card is valid", () => {
    expect(CARDS.length).toBeGreaterThanOrEqual(11);
    expect(validateSet(CARDS)).toEqual([]);
    for (const card of CARDS) expect(validateCard(card), card.id).toEqual([]);
  });

  it("every card's call exists on the kit", () => {
    const api = kitApi(new Kit(measure));
    for (const card of CARDS.filter((c) => c.mode === "2d")) expect(api, card.call).toHaveProperty(card.call.slice(4));
  });

  it("every example draws without error", () => {
    for (const card of CARDS.filter((c) => c.mode === "2d")) {
      const kit = new Kit(measure);
      expect(runChunk(card.example, { kit: kitApi(kit) }), card.id).toBeNull();
    }
  });

  it("every listed anchor resolves on the part the example draws first", () => {
    for (const card of CARDS.filter((c) => c.mode === "2d" && c.anchors.length > 0)) {
      const kit = new Kit(measure);
      runChunk(card.example, { kit: kitApi(kit) });
      // The asset's own part: the first one added under its call name (kit.add("heart", ...)), else the first part.
      const items = kit.mark().items;
      const id = (items.find((i) => i.kind === camel(card.id)) ?? items[0])?.id;
      for (const anchor of card.anchors) {
        expect(() => kit.leader("note", `${id}.${anchor.name}`), `${card.id}.${anchor.name}`).not.toThrow();
      }
    }
  });

  it("every gallery variant draws without error or layout notes", () => {
    for (const asset of ASSETS_2D) {
      for (const code of asset.gallery ?? []) {
        const kit = new Kit(measure);
        expect(runChunk(code, { kit: kitApi(kit) }), `${asset.card.id}: ${code}`).toBeNull();
        expect(kit.check(), `${asset.card.id}: ${code}`).toEqual([]);
      }
    }
  });

  it("every asset example lays out with no layout notes", () => {
    for (const asset of ASSETS_2D) {
      const kit = new Kit(measure);
      runChunk(asset.card.example, { kit: kitApi(kit) });
      expect(kit.check(), asset.card.id).toEqual([]);
    }
  });

  it("every asset builder answers bad input with an Error, not a crash", () => {
    for (const asset of ASSETS_2D) {
      for (const args of [[], [null], [42], ["nonsense"], [{ nonsense: true }]]) {
        const kit = new Kit(measure);
        try {
          asset.build(kit, ...args);
        } catch (err) {
          expect(err, `${asset.card.id}(${JSON.stringify(args)})`).toBeInstanceOf(Error);
          expect((err as Error).message.length, asset.card.id).toBeGreaterThan(10);
        }
      }
    }
  });

  it("the committed catalog is current", async () => {
    const cards = [...CARDS].sort((a, b) => a.id.localeCompare(b.id));
    const catalog = { hash: await sha256(JSON.stringify(cards)), cards };
    await expect(JSON.stringify(catalog, null, 2) + "\n").toMatchFileSnapshot("./catalog.json");
  });
});
