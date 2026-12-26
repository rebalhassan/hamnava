import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "stack",
  call: "kit.stack",
  mode: "2d",
  kind: "board",
  domain: "general",
  summary: "A whole board of 2 to 7 layers or levels, top first, each with a short note.",
  aliases: ["layers", "levels", "hierarchy", "tiers", "stack", "pyramid"],
  answers: ["what are the layers of the internet", "what are the layers of the atmosphere", "how is a web app stacked"],
  anchors: [],
  params: [
    { name: "title", note: "the subject in 3 to 6 words" },
    { name: "layers", note: "2 to 7 of {name, note}, top first" },
    { name: "caption", note: "the one sentence to remember" },
  ],
  example: "kit.stack({title: 'The internet in layers', layers: [{name: 'Application', note: 'web pages and email'}, {name: 'Transport', note: 'TCP splits data into packets'}, {name: 'Network', note: 'IP routes packets between networks'}, {name: 'Link', note: 'wires and radio move bits'}], caption: 'Each layer only talks to the ones next to it.'})",
};
