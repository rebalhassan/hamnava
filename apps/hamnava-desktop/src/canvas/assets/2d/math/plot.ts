import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "plot",
  call: "kit.plot",
  mode: "2d",
  kind: "part",
  domain: "math",
  summary: "A graph of y = f(x) that traces itself in, with optional sample dots, a ghost line and axis labels.",
  aliases: ["graph", "chart", "function", "curve", "line graph", "sine curve", "exponential"],
  answers: ["what does exponential growth look like", "graph of sin x", "how does speed change over time"],
  anchors: [
    { name: "origin", note: "where the axes meet" },
    { name: "start", note: "the first point of the curve" },
    { name: "end", note: "the last point of the curve" },
    { name: "peak", note: "the highest point of the curve" },
    { name: "trough", note: "the lowest point of the curve" },
  ],
  params: [
    { name: "fn", note: "a function of x, like x => Math.sin(x); must stay finite" },
    { name: "x", note: "[from, to]", default: "[0, 1]" },
    { name: "dots", note: "how many sample dots" },
    { name: "ghost", note: "true shows the whole curve faintly first" },
    { name: "label, xLabel, yLabel", note: "short text for the curve and axes" },
  ],
  example: "const p = kit.plot(x => Math.sin(x), {x: [0, 6.28], label: 'y = sin x', xLabel: 'x'}); kit.leader('highest point', p + '.peak')",
};
