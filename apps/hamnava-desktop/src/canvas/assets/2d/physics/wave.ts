import type { AssetCard } from "../../card";

export const card: AssetCard = {
  id: "wave",
  call: "kit.wave",
  mode: "2d",
  kind: "part",
  domain: "physics",
  summary: "A moving wave along an axis; pair adds a second wave at right angles, as light's electric and magnetic fields.",
  aliases: ["electromagnetic wave", "light wave", "sine wave", "radio wave", "oscillation", "em wave", "sound wave"],
  answers: ["how does light travel", "what is an electromagnetic wave", "why do radios work", "what is wavelength"],
  anchors: [
    { name: "crest", note: "the first high point" },
    { name: "trough", note: "the first low point" },
    { name: "start", note: "where the wave begins on its axis" },
    { name: "end", note: "where the wave ends on its axis" },
    { name: "e", note: "the electric field wave (pair only)" },
    { name: "b", note: "the magnetic field wave (pair only)" },
  ],
  params: [
    { name: "pair", note: "true adds the second wave at right angles" },
    { name: "cycles", note: "how many waves fit", range: [0.5, 8], default: "3" },
    { name: "speed", note: "how fast it travels", default: "1" },
    { name: "label, label2", note: "short symbols for the two waves, like E and B" },
  ],
  example: "const w = kit.wave({pair: true}); kit.leader('electric field, up and down', w + '.e', {name: 'E', color: 'teal'}); kit.leader('magnetic field, side to side', w + '.b', {name: 'B', color: 'gold', side: 'below'})",
};
