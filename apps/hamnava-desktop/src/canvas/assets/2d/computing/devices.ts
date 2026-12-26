// Network device icons drawn in code, each in a box 100 units tall and its own width, flat fills with ink
// outlines in the house style. Used by the network asset.
import { COLORS, PAPER, line, tint } from "../../../kit";

export const DEVICES = ["laptop", "desktop", "phone", "server", "router", "switch", "ap", "cloud", "firewall"] as const;
export type Device = typeof DEVICES[number];

/** Each icon's width for a height of 1. */
export const ASPECT: Record<Device, number> = {
  laptop: 1.3, desktop: 1.1, phone: 0.6, server: 0.8, router: 1.3, switch: 1.6, ap: 1.1, cloud: 1.7, firewall: 1.3,
};

/** Other words for each device type, for reading `type` and guessing from a node's name. */
const WORDS: [Device, RegExp][] = [
  ["firewall", /fire\s*wall/],
  ["router", /router|gateway|modem/],
  ["ap", /access\s*point|wi-?fi|wireless|\bwap\b|\bap\b|hotspot/],
  ["server", /server|database|\bdb\b|\bnas\b|mail|\bdns\b|dhcp|backend|\bapi\b/],
  ["switch", /switch|\bhub\b/],
  ["cloud", /internet|cloud|\bisp\b|\bwan\b|\bweb\b|online/],
  ["laptop", /laptop|notebook|macbook|chromebook/],
  ["phone", /phone|mobile|tablet|ipad|android|smartphone|cell/],
  ["desktop", /\bpc\b|desktop|computer|workstation|client|\bmac\b|imac|printer|tv|console|device/],
];

/** The device `v` names ('wifi', 'access point', 'pc'...), or undefined. */
export function deviceWord(v: string): Device | undefined {
  const s = v.toLowerCase();
  if ((DEVICES as readonly string[]).includes(s)) return s as Device;
  return WORDS.find(([, re]) => re.test(s))?.[0];
}

/** The device a node named `name` most likely is; a computer when the name says nothing. */
export function guessDevice(name: string): Device {
  return deviceWord(name) ?? "desktop";
}

/** Draws `d` with its box's top-left at (x, y) and height `h`. */
export function drawDevice(c: CanvasRenderingContext2D, d: Device, x: number, y: number, h: number, alpha = 1): void {
  const k = h / 100;
  c.save();
  c.globalAlpha = alpha;
  c.translate(x, y);
  c.scale(k, k);
  const lw = 2.5 / k;
  const ink = COLORS.ink;
  const box = (x0: number, y0: number, w: number, hh: number, fill: string, r = 6): void => {
    c.beginPath();
    c.roundRect(x0, y0, w, hh, r);
    c.fillStyle = fill;
    c.fill();
    c.strokeStyle = ink;
    c.lineWidth = lw;
    c.stroke();
  };
  const dot = (cx: number, cy: number, r: number, fill: string): void => {
    c.beginPath();
    c.arc(cx, cy, r, 0, Math.PI * 2);
    c.fillStyle = fill;
    c.fill();
  };
  const screen = tint(COLORS.teal, 0.55);
  switch (d) {
    case "laptop": {
      box(20, 8, 90, 66, COLORS.box, 6);
      box(28, 16, 74, 50, screen, 2);
      c.beginPath();
      c.moveTo(10, 78); c.lineTo(120, 78); c.lineTo(130, 92); c.lineTo(0, 92); c.closePath();
      c.fillStyle = tint(COLORS.grey, 0.55);
      c.fill();
      c.strokeStyle = ink;
      c.lineWidth = lw;
      c.lineJoin = "round";
      c.stroke();
      line(c, [[54, 85], [76, 85]], ink, lw);
      break;
    }
    case "desktop": {
      box(4, 4, 102, 66, COLORS.box, 6);
      box(12, 12, 86, 50, screen, 2);
      box(47, 70, 16, 14, tint(COLORS.grey, 0.55), 1);
      box(28, 84, 54, 10, tint(COLORS.grey, 0.55), 4);
      break;
    }
    case "phone": {
      box(8, 2, 44, 96, COLORS.box, 10);
      box(13, 12, 34, 70, screen, 2);
      dot(30, 90, 3.5, ink);
      break;
    }
    case "server": {
      const fill = tint(COLORS.blue, 0.72);
      for (const top of [4, 35, 66]) {
        box(6, top, 68, 30, fill, 4);
        line(c, [[14, top + 15], [38, top + 15]], ink, lw);
        dot(56, top + 15, 4, COLORS.green);
        dot(65, top + 15, 4, COLORS.green);
      }
      break;
    }
    case "router": {
      for (const [x0, x1] of [[34, 24], [96, 106]]) {
        line(c, [[x0, 46], [x1, 8]], ink, lw * 1.6);
        dot(x1, 8, 5, ink);
      }
      box(4, 44, 122, 46, tint(COLORS.blue, 0.55), 10);
      for (let i = 0; i < 5; i++) dot(28 + i * 14, 67, 4, i < 4 ? COLORS.green : COLORS.gold);
      line(c, [[96, 67], [112, 67]], ink, lw);
      break;
    }
    case "switch": {
      box(4, 30, 152, 50, tint(COLORS.teal, 0.6), 6);
      for (let i = 0; i < 8; i++) {
        c.fillStyle = ink;
        c.fillRect(16 + i * 17, 54, 11, 12);
        dot(21.5 + i * 17, 44, 2.6, COLORS.green);
      }
      break;
    }
    case "ap": {
      const purple = COLORS.purple;
      c.beginPath();
      c.ellipse(55, 82, 42, 13, 0, 0, Math.PI * 2);
      c.fillStyle = tint(purple, 0.6);
      c.fill();
      c.strokeStyle = ink;
      c.lineWidth = lw;
      c.stroke();
      dot(55, 82, 4, PAPER);
      c.lineCap = "round";
      for (const rad of [16, 32, 48]) {
        c.beginPath();
        c.arc(55, 62, rad, -Math.PI * 0.78, -Math.PI * 0.22);
        c.strokeStyle = purple;
        c.lineWidth = 7;
        c.stroke();
      }
      dot(55, 62, 6, purple);
      break;
    }
    case "cloud": {
      const puffs: [number, number, number][] = [[46, 64, 27], [82, 44, 34], [122, 54, 28], [144, 72, 20], [100, 70, 26], [28, 78, 16]];
      const fill = tint(COLORS.blue, 0.78);
      c.strokeStyle = COLORS.blue;
      c.lineWidth = lw * 2;
      for (const [cx, cy, r] of puffs) { c.beginPath(); c.arc(cx, cy, r, 0, Math.PI * 2); c.stroke(); }
      c.beginPath();
      c.roundRect(28, 62, 116, 32, 16);
      c.stroke();
      c.fillStyle = fill;
      for (const [cx, cy, r] of puffs) { c.beginPath(); c.arc(cx, cy, r, 0, Math.PI * 2); c.fill(); }
      c.beginPath();
      c.roundRect(28, 62, 116, 32, 16);
      c.fill();
      break;
    }
    case "firewall": {
      box(4, 14, 122, 78, tint(COLORS.copper, 0.45), 3);
      const rows = 5;
      const rh = 78 / rows;
      for (let i = 1; i < rows; i++) line(c, [[4, 14 + i * rh], [126, 14 + i * rh]], tint(COLORS.copper, -0.35), lw);
      for (let i = 0; i < rows; i++) {
        const off = i % 2 === 0 ? 0 : 20;
        for (let x0 = 24 + off; x0 < 124; x0 += 40) line(c, [[x0, 14 + i * rh], [x0, 14 + (i + 1) * rh]], tint(COLORS.copper, -0.35), lw);
      }
      break;
    }
  }
  c.restore();
}

