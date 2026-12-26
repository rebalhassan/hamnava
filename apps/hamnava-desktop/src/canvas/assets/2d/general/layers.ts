import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "layers",
  call: "kit.layers",
  mode: "2d",
  kind: "part",
  domain: "general",
  summary: "A cross-section of 1 to 8 horizontal bands, edge to edge, each with a label, note, colour and thickness.",
  aliases: ["cross section", "cutaway", "strata", "bands", "slice", "layers of the earth", "pcb stackup"],
  answers: ["what is inside the earth", "what does a circuit board look like in cross section", "what are the layers of skin"],
  anchors: [
    { name: "top", note: "the top edge of the stack" },
    { name: "bottom", note: "the bottom edge of the stack" },
    { name: "band1", note: "the first (top) band; band2, band3... follow down" },
  ],
  params: [
    { name: "bands", note: "1 to 8 of {label, note, color, weight}; weight is the band's share of height" },
    { name: "o", note: "place: {slot, at, span}" },
  ],
  example: "const g = kit.layers([{label: 'Crust', note: '5-70 km of rock', weight: 0.5}, {label: 'Mantle', note: 'hot rock that slowly flows', color: 'copper'}, {label: 'Core', note: 'iron and nickel', color: 'gold'}]); kit.leader('thinnest under the oceans', g + '.band1')",
};
