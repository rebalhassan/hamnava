import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "compare",
  call: "kit.compare",
  mode: "2d",
  kind: "board",
  domain: "general",
  summary: "A whole board comparing two things side by side, with a few points on each.",
  aliases: ["versus", "vs", "difference", "comparison", "pros and cons", "contrast"],
  answers: ["what is the difference between AC and DC", "mitosis vs meiosis", "TCP or UDP which is better"],
  anchors: [],
  params: [
    { name: "title", note: "the subject in 3 to 6 words" },
    { name: "left", note: "{name, points: [2-4 short points]}" },
    { name: "right", note: "{name, points: [2-4 short points]}" },
    { name: "caption", note: "the one sentence to remember" },
  ],
  example: "kit.compare({title: 'AC vs DC', left: {name: 'AC', points: ['direction flips 50 times a second', 'transformers step it up or down']}, right: {name: 'DC', points: ['flows one way only', 'what batteries give']}, caption: 'Both move charge; only AC keeps changing direction.'})",
};
