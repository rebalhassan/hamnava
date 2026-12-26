import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "charge",
  call: "kit.charge",
  mode: "2d",
  kind: "part",
  domain: "physics",
  summary: "A positive or negative point charge with its electric field lines pointing out (+) or in (−).",
  aliases: ["electric charge", "proton", "electron", "electric field", "field lines", "static electricity"],
  answers: ["why do opposite charges attract", "what does an electric field look like", "what is static electricity"],
  anchors: [
    { name: "center", note: "the charge itself" },
    { name: "top", note: "top edge of the charge" },
    { name: "bottom", note: "bottom edge of the charge" },
    { name: "left", note: "left edge of the charge" },
    { name: "right", note: "right edge of the charge" },
  ],
  params: [
    { name: "sign", note: "'+' or '-'" },
    { name: "field", note: "false hides the field lines" },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  example: "const p = kit.charge('+', {slot: 'left'}); const n = kit.charge('-', {slot: 'right'}); kit.arrow(p + '.right', n + '.left', {label: 'attract'})",
};
