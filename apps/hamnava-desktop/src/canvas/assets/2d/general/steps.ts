import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "steps",
  call: "kit.steps",
  mode: "2d",
  kind: "board",
  domain: "general",
  summary: "A whole board for a process: 2 to 6 numbered steps in order, each with a short note.",
  aliases: ["process", "sequence", "procedure", "pipeline", "flow", "stages", "how it works"],
  answers: ["how does a fridge keep food cold", "what are the steps to make bread", "how does a bill become a law"],
  anchors: [],
  params: [
    { name: "title", note: "the subject in 3 to 6 words" },
    { name: "steps", note: "2 to 6 of {name, note}: name 1-3 words, note 4-9 words on what happens and why" },
    { name: "caption", note: "the one sentence to remember" },
  ],
  example: "kit.steps({title: 'How a fridge moves heat', steps: [{name: 'Compress', note: 'squeezing the gas makes it hot'}, {name: 'Condense', note: 'coils at the back shed that heat'}, {name: 'Expand', note: 'a valve drops the pressure, so it turns icy'}, {name: 'Evaporate', note: 'the icy liquid soaks up heat inside'}], caption: 'Heat is pumped from inside the fridge out into the room.'})",
};
