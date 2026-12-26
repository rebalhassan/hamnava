// Pulse: a part swells and relaxes at a rate per minute, as a heartbeat (lub-dub) or a breath (smooth sine).
// Scales about the part's own origin, so build the part around its origin (capsule, lathe, disc do).
import type { Kit3D, Live } from "../../../kit3d/kit3d";
import type { Asset3d } from "../../asset3d";
import { num, partState } from "./motion-util";

const bump = (t: number, from: number, to: number): number => (t > from && t < to ? Math.sin((Math.PI * (t - from)) / (to - from)) ** 2 : 0);

/** 0..1 swelling at cycle position t in [0, 1): zero at t = 0. */
export function pulseShape(shape: "beat" | "breath", t: number): number {
  return shape === "beat" ? Math.min(1, bump(t, 0, 0.16) + 0.65 * bump(t, 0.26, 0.44)) : (1 - Math.cos(2 * Math.PI * t)) / 2;
}

function build(kit: Kit3D, o: { part: string; rate: Live; amount?: Live; shape?: "beat" | "breath" }): string {
  if (!o || typeof o !== "object") throw new Error("pulse needs {part, rate}: send e.g. {part: 'heart', rate: 72, amount: 0.12}");
  const p = partState(kit, o.part);
  const shape = o.shape ?? "beat";
  if (shape !== "beat" && shape !== "breath") throw new Error('pulse shape must be "beat" or "breath": send one of those');
  num(kit, "pulse rate", o.rate, NaN, true);
  const amount0 = num(kit, "pulse amount", o.amount, 0.1);
  if (amount0 < 0 || amount0 > 0.5) throw new Error("pulse amount is the scale change 0 to 0.5: send e.g. 0.1");
  const rest = ((p.obj.userData.pulseRest as [number, number, number] | undefined) ??= p.obj.scale.toArray() as [number, number, number]);
  let cycle = 0; // position in the beat, in cycles
  return kit.drive(p.id, (_t, dt) => {
    cycle = (cycle + (num(kit, "pulse rate", o.rate, 60, true) / 60) * dt) % 1;
    const k = 1 + Math.min(0.5, Math.max(0, num(kit, "pulse amount", o.amount, 0.1))) * pulseShape(shape, cycle);
    p.obj.scale.set(rest[0] * k, rest[1] * k, rest[2] * k);
  }, "pulse");
}

export const asset: Asset3d = {
  card: {
    id: "pulse", mode: "3d", kind: "mechanism", domain: "biology", call: "kit3d.pulse",
    summary: "Swells and relaxes a part at a rate per minute: a beating heart (lub-dub) or a breathing lung.",
    aliases: ["heartbeat", "breathing", "throb", "beat", "inflate and deflate"],
    answers: ["how does the heart beat", "show lungs breathing", "make something pulse"],
    anchors: [],
    params: [
      { name: "part", note: "id of the part that swells" }, { name: "rate", note: "per minute: heartbeat 72, breaths 14; number or slider name" },
      { name: "amount", note: "scale change, 0 to 0.5", range: [0, 0.5], default: "0.1" }, { name: "shape", note: "beat (sharp lub-dub) or breath (smooth sine)", default: "beat" },
    ],
    facts: "Scales about the part's origin from its rest scale, so it returns to the exact rest size each cycle. Slow it down to show it.",
    example: "kit3d.capsule({id: 'heart', radius: 0.05, length: 0.12, material: {preset: 'paint', color: '#b3262e'}}); kit3d.pulse({part: 'heart', rate: 72, amount: 0.15})",
  },
  build,
  gallery: ["kit3d.capsule({id: 'lung', radius: 0.08, length: 0.2}); kit3d.pulse({part: 'lung', rate: 14, amount: 0.2, shape: 'breath'})"],
};
