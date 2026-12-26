import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "hub",
  call: "kit.hub",
  mode: "2d",
  kind: "board",
  domain: "general",
  summary: "A whole board with one thing in the centre and 2 to 6 parts or connections around it.",
  aliases: ["hub and spoke", "mind map", "parts of", "components", "connections", "made of"],
  answers: ["what is a computer made of", "what does the liver connect to", "what are the parts of a plant cell"],
  anchors: [],
  params: [
    { name: "title", note: "the subject in 3 to 6 words" },
    { name: "center", note: "{name, note}: the one thing" },
    { name: "parts", note: "2 to 6 of {name, note, link}; link labels its arrow" },
    { name: "flow", note: "'out' (default) or 'in': which way the arrows point" },
    { name: "caption", note: "the one sentence to remember" },
  ],
  example: "kit.hub({title: 'What a CPU talks to', center: {name: 'CPU', note: 'runs every instruction'}, parts: [{name: 'RAM', note: 'holds running programs', link: 'reads'}, {name: 'Storage', note: 'keeps files when off', link: 'loads'}, {name: 'GPU', note: 'draws the screen', link: 'sends'}], caption: 'The CPU sits in the middle of everything.'})",
};
