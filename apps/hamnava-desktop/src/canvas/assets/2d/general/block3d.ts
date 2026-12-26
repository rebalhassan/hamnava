import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "block3d",
  call: "kit.block3d",
  mode: "2d",
  kind: "part",
  domain: "general",
  summary: "A solid block drawn in oblique 3D, only for a real solid object (a plate, a trace, a chip, a brick).",
  aliases: ["solid", "cuboid", "box shape", "slab", "chip", "plate", "brick"],
  answers: ["how thick is a copper trace", "what shape is a microchip die", "show me the size of this plate"],
  anchors: [
    { name: "top", note: "centre of the top face" },
    { name: "front", note: "centre of the front face" },
    { name: "side", note: "centre of the right side face" },
    { name: "base", note: "middle of the bottom front edge" },
  ],
  params: [
    { name: "size", note: "[width, height, depth] in any unit; scaled to fit" },
    { name: "color", note: "one of the kit colours; default copper" },
    { name: "id, slot, at, span", note: "place it, in the same object" },
  ],
  facts: "Never use for a field, a force or an idea.",
  example: "const b = kit.block3d({size: [4, 0.4, 3], color: 'copper'}); kit.dimension(b, 'height', '35 µm'); kit.leader('copper trace', b + '.top')",
};
