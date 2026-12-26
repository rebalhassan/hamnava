import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "axes3d",
  call: "kit.axes3d",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "An x-y-z axis triad that says which way is which in an oblique 3D drawing.",
  aliases: ["axes", "coordinate system", "xyz", "3d axes", "direction triad"],
  answers: ["which way is x y and z", "show the coordinate axes", "what direction does the field point"],
  anchors: [
    { name: "x", note: "tip of the x arrow" },
    { name: "y", note: "tip of the y arrow (into the page)" },
    { name: "z", note: "tip of the z arrow (up)" },
  ],
  params: [{ name: "o", note: "place: {slot, at, span}; a corner slot keeps it out of the way" }],
  example: "const a = kit.axes3d({slot: 'top-left'}); kit.leader('up', a + '.z')",
};
