import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "cycle",
  call: "kit.cycle",
  mode: "2d",
  kind: "board",
  domain: "general",
  summary: "A whole board for a loop: 3 to 6 stages around a circle that keeps repeating, with an optional centre.",
  aliases: ["loop", "cycle", "circular process", "feedback loop", "life cycle", "repeating"],
  answers: ["how does the water cycle work", "what is the life cycle of a butterfly", "how does a four stroke engine keep running"],
  anchors: [],
  params: [
    { name: "title", note: "the subject in 3 to 6 words" },
    { name: "steps", note: "3 to 6 of {name, note}, in loop order" },
    { name: "center", note: "optional word in the middle: what keeps going round" },
    { name: "caption", note: "the one sentence to remember" },
  ],
  example: "kit.cycle({title: 'The water cycle', steps: [{name: 'Evaporate', note: 'sun heats seas into vapour'}, {name: 'Condense', note: 'vapour cools into cloud droplets'}, {name: 'Precipitate', note: 'heavy droplets fall as rain'}, {name: 'Collect', note: 'rivers carry water back to sea'}], center: 'water', caption: 'The same water goes round again and again.'})",
};
