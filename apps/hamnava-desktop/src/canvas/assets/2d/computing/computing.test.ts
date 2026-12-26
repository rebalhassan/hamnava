import { describe, expect, it } from "vitest";
import { runChunk } from "../../../chunk";
import { type Built, type Pt, Kit, overlap } from "../../../kit";
import { assetKitApi } from "../../api";
import { ASSETS } from ".";
import { guessDevice } from "./devices";
import { apply } from "./linear";
import { route } from "./network";
import { PRESETS } from "./packet";
import { activations, labelSpot } from "./sequence";
import { order } from "./state-machine";
import { arrange, bst, bstSearch } from "./tree";

const measure = (text: string, font: string): number => text.length * Number(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? 16) * 0.55;

/** Runs `code` on a fresh kit and returns the first part of `kind` as built. */
function build(code: string, kind: string): { built: Built; kit: Kit; id: string } {
  const kit = new Kit(measure);
  const err = runChunk(code, { kit: assetKitApi(kit) });
  expect(err, code).toBeNull();
  const item = kit.mark().items.find((i) => i.kind === kind);
  expect(item, code).toBeDefined();
  return { built: item?.built as Built, kit, id: item?.id as string };
}

const inside = (b: Built, p: Pt): boolean => p[0] >= b.bounds.x - 1 && p[0] <= b.bounds.x + b.bounds.w + 1 && p[1] >= b.bounds.y - 1 && p[1] <= b.bounds.y + b.bounds.h + 1;

describe("computing assets: every drawing is clean", () => {
  const cases = ASSETS.flatMap((a) => [a.card.example, ...(a.gallery ?? [])].map((code) => ({ code, kind: a.card.call.slice(4) })));
  it.each(cases)("$kind: no two of its own texts overlap, anchors sit on it ($code)", ({ code, kind }) => {
    const kit = new Kit(measure);
    expect(runChunk(code, { kit: assetKitApi(kit) })).toBeNull();
    for (const item of kit.mark().items.filter((i) => i.kind === kind)) {
      const b = item.built as Built;
      for (let i = 0; i < b.texts.length; i++) {
        for (let j = i + 1; j < b.texts.length; j++) {
          expect(overlap(b.texts[i].rect, b.texts[j].rect), `"${b.texts[i].text}" vs "${b.texts[j].text}"`).toBe(false);
        }
      }
      for (const [name, p] of Object.entries(b.anchors ?? {})) expect(inside(b, p), `${kind}.${name}`).toBe(true);
    }
  });
});

describe("tree", () => {
  it("inserts keys in order into the right BST shape", () => {
    const root = bst([50, 30, 70, 20, 40, 60, 80].map(String));
    expect(root?.label).toBe("50");
    expect(root?.kids.map((k) => k?.label)).toEqual(["30", "70"]);
    expect(root?.kids[0]?.kids.map((k) => k?.label)).toEqual(["20", "40"]);
    expect(root?.kids[1]?.kids.map((k) => k?.label)).toEqual(["60", "80"]);
  });

  it("compares numbers as numbers and skips duplicates", () => {
    const root = bst(["10", "9", "100", "9"]);
    expect(root?.kids[0]?.label).toBe("9");
    expect(root?.kids[1]?.label).toBe("100");
    expect(arrange(root as NonNullable<typeof root>).list).toHaveLength(3);
  });

  it("sorted input makes a chain to the right", () => {
    const { list, levels } = arrange(bst(["1", "2", "3", "4"]) as NonNullable<ReturnType<typeof bst>>);
    expect(levels).toBe(4);
    expect(list.map((p) => p.x)).toEqual([0, 1, 2, 3]);
  });

  it("search visits one node per level and finds the key", () => {
    const root = bst(["8", "4", "12", "2", "6", "10", "14"]);
    const s = bstSearch(root, "10");
    expect(s.found).toBe(true);
    expect(s.path.map((n) => n.label)).toEqual(["8", "12", "10"]);
    expect(bstSearch(root, "11").found).toBe(false);
  });

  it("lays out with no two nodes overlapping and left children left of their parent", () => {
    const { built } = build("kit.tree({keys: [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15]})", "tree");
    const a = built.anchors ?? {};
    expect(a["4"][0]).toBeLessThan(a["8"][0]);
    expect(a["12"][0]).toBeGreaterThan(a["8"][0]);
    expect(a["4"][1]).toBeGreaterThan(a["8"][1]);
    const xs = Array.from({ length: 15 }, (_, i) => a[String(i + 1)][0]);
    for (let i = 1; i < xs.length; i++) expect(xs[i]).toBeGreaterThan(xs[i - 1] + 20);
    expect(a.found).toBeUndefined();
  });

  it("keeps a lone right child to the right", () => {
    const { built } = build("kit.tree({root: {key: 'A', right: 'B'}})", "tree");
    expect((built.anchors ?? {}).B[0]).toBeGreaterThan((built.anchors ?? {}).A[0]);
  });

  it("answers names with dots by an underscore anchor and marks the found node", () => {
    const { built } = build("kit.tree({root: {name: 'docs', children: ['a.txt', 'b.txt']}, layout: 'indent'})", "tree");
    expect(Object.keys(built.anchors ?? {})).toContain("a_txt");
    const s = build("kit.tree({keys: [5, 3, 8], search: 8})", "tree");
    expect(s.built.anchors?.found).toEqual(s.built.anchors?.["8"]);
  });

  it("explains bad input", () => {
    const kit = new Kit(measure);
    const tree = assetKitApi(kit).tree as (o: unknown) => string;
    expect(() => tree({})).toThrow(/keys .* or root/);
    expect(() => tree({keys: Array.from({ length: 9 }, (_, i) => i)})).toThrow(/levels deep/);
    expect(() => tree({keys: [1, 2], search: 2, layout: "indent"})).toThrow(/indent/);
    expect(() => tree({keys: [1], layuot: "down"})).toThrow(/did you mean layout/);
  });
});

describe("network", () => {
  it("guesses devices from names", () => {
    expect(guessDevice("Home router")).toBe("router");
    expect(guessDevice("Wi-Fi access point")).toBe("ap");
    expect(guessDevice("Web server")).toBe("server");
    expect(guessDevice("The Internet")).toBe("cloud");
    expect(guessDevice("My laptop")).toBe("laptop");
    expect(guessDevice("iPhone")).toBe("phone");
    expect(guessDevice("Firewall")).toBe("firewall");
    expect(guessDevice("Bob")).toBe("desktop");
  });

  it("routes packets by the fewest hops", () => {
    const links = [{ a: 0, b: 1, wireless: false }, { a: 1, b: 2, wireless: false }, { a: 2, b: 3, wireless: false }, { a: 0, b: 3, wireless: false }];
    expect(route(4, links, 0, 3)).toEqual([0, 3]);
    expect(route(4, links, 1, 3)).toEqual([1, 0, 3]);
    expect(route(5, links, 0, 4)).toBeNull();
  });

  it("draws every topology with an anchor per device and per link", () => {
    for (const [t, links] of [["star", 5], ["ring", 5], ["mesh", 10], ["tree", 6]] as const) {
      const { built } = build(`kit.network({topology: '${t}', count: 5})`, "network");
      const a = built.anchors ?? {};
      expect(Object.keys(a).filter((k) => /^link\d+$/.test(k)), t).toHaveLength(links);
      expect(Object.keys(a).filter((k) => /^node\d+$/.test(k)).length, t).toBeGreaterThanOrEqual(5);
    }
    const bus = build("kit.network({topology: 'bus', count: 4})", "network").built;
    expect(bus.anchors?.bus).toBeDefined();
  });

  it("keeps device icons apart", () => {
    const { built } = build("kit.network({nodes: ['Internet', 'Router', 'Wi-Fi', 'Laptop', 'Phone', 'Desktop', 'Firewall'], links: [['Internet', 'Firewall'], ['Firewall', 'Router'], ['Router', 'Wi-Fi'], ['Router', 'Desktop'], ['Wi-Fi', 'Laptop'], ['Wi-Fi', 'Phone']]})", "network");
    const a = built.anchors ?? {};
    const pts = ["Internet", "Router", "Wi-Fi", "Laptop", "Phone", "Desktop", "Firewall"].map((n) => a[n]);
    for (let i = 0; i < pts.length; i++) for (let j = i + 1; j < pts.length; j++) expect(Math.hypot(pts[i][0] - pts[j][0], pts[i][1] - pts[j][1])).toBeGreaterThan(60);
  });

  it("explains bad input with the names it knows", () => {
    const net = assetKitApi(new Kit(measure)).network as (o: unknown) => string;
    expect(() => net({ topology: "starr" })).toThrow(/did you mean star/);
    expect(() => net({ nodes: ["A", "B"], links: [["A", "C"]] })).toThrow(/no device "C"/);
    expect(() => net({ nodes: ["A", "A"], links: [] })).toThrow(/two devices/);
    expect(() => net({ topology: "star", packet: ["PC 1", "Nowhere"] })).toThrow(/no device/);
  });
});

describe("sequence", () => {
  it("opens a bar on a request and closes it on the reply", () => {
    const bars = activations(3, [
      { from: 0, to: 1, label: "", reply: false },
      { from: 1, to: 2, label: "", reply: false },
      { from: 2, to: 1, label: "", reply: true },
      { from: 1, to: 0, label: "", reply: true },
    ]);
    expect(bars).toContainEqual({ actor: 2, from: 1, to: 2, level: 1 });
    expect(bars).toContainEqual({ actor: 1, from: 0, to: 3, level: 1 });
  });

  it("keeps messages in time order down the page and reads '-->' as a reply", () => {
    const { built } = build("kit.sequence({messages: ['A -> B: one', 'B --> A: two', 'A -> A: three', 'A -> B: four']})", "sequence");
    const a = built.anchors ?? {};
    const ys = [1, 2, 3, 4].map((i) => a[`msg${i}`][1]);
    for (let i = 1; i < ys.length; i++) expect(ys[i]).toBeGreaterThan(ys[i - 1]);
    expect(a.A[0]).toBeLessThan(a.B[0]);
    expect(a.actor1).toEqual(a.A);
  });

  it("puts each label above its own arrow", () => {
    const { built } = build("kit.sequence({messages: ['Client -> Server: SYN', 'Server -> Client: SYN-ACK', 'Client -> Server: ACK']})", "sequence");
    const a = built.anchors ?? {};
    for (const [i, word] of ["SYN", "SYN-ACK", "ACK"].entries()) {
      const t = built.texts.find((x) => x.text === word);
      expect(t, word).toBeDefined();
      const y = a[`msg${i + 1}`][1];
      expect((t?.rect.y ?? 0) + (t?.rect.h ?? 0)).toBeLessThanOrEqual(y);
      expect(t?.rect.y ?? 0).toBeGreaterThan(y - 60);
    }
  });

  it("puts a label that passes over a lifeline in the gap by the sender, or on a backing when it will not fit", () => {
    expect(labelSpot(100, 300, [], 80)).toEqual({ cx: 200, backed: false });
    expect(labelSpot(100, 600, [350], 120)).toEqual({ cx: 225, backed: false });
    expect(labelSpot(600, 100, [350], 120)).toEqual({ cx: 475, backed: false });
    expect(labelSpot(100, 600, [350], 300)).toEqual({ cx: 350, backed: true });
  });

  it("draws no message label across a lifeline it does not end on when the gap by its sender has room", () => {
    const seq = ASSETS.find((x) => x.card.id === "sequence");
    // The last gallery case is the one whose label is too long for any gap, so it is backed instead.
    for (const code of [seq?.card.example ?? "", ...(seq?.gallery ?? []).slice(0, -1)]) {
      const { built } = build(code, "sequence");
      const a = built.anchors ?? {};
      const lifelines = Object.keys(a).filter((k) => /^actor\d+$/.test(k)).map((k) => a[k]);
      const headBottom = Math.max(...lifelines.map((p) => p[1])) + 20;
      const msgs = Object.keys(a).filter((k) => /^msg\d+$/.test(k)).map((k) => a[k]);
      for (const t of built.texts.filter((x) => x.rect.y > headBottom)) {
        // The message this label belongs to: the arrow just below it.
        const arrowY = Math.min(...msgs.map((m) => m[1]).filter((y) => y >= t.rect.y + t.rect.h - 1));
        const msg = msgs.find((m) => m[1] === arrowY);
        for (const [x] of lifelines) {
          if (!(x > t.rect.x + 2 && x < t.rect.x + t.rect.w - 2)) continue;
          // Every label in these examples fits the gap by its sender, so none needs a backing.
          expect.fail(`"${t.text}" crosses the lifeline at ${Math.round(x)} (message at ${msg?.[1]})`);
        }
      }
    }
  });

  it("explains bad input", () => {
    const seq =assetKitApi(new Kit(measure)).sequence as (o: unknown) => string;
    expect(() => seq({ actors: ["Browser", "Server"], messages: ["Browser -> Sever: GET"] })).toThrow(/did you mean Server/);
    expect(() => seq({ messages: ["hello"] })).toThrow(/is not a message/);
    expect(() => seq({ messages: Array.from({ length: 17 }, () => "A -> B: x") })).toThrow(/at most 16/);
  });
});

describe("stack and queue", () => {
  it("push and pop work at the top of a stack, dequeue at the front of a queue", () => {
    expect(apply("stack", ["a", "b"], "push", "c")).toEqual({ after: ["a", "b", "c"], moved: "c" });
    expect(apply("stack", ["a", "b", "c"], "pop", "")).toEqual({ after: ["a", "b"], moved: "c" });
    expect(apply("queue", ["a", "b", "c"], "pop", "")).toEqual({ after: ["b", "c"], moved: "a" });
    expect(apply("queue", ["a"], "push", "z")).toEqual({ after: ["a", "z"], moved: "z" });
  });

  it("marks the top after a pop and the front after a dequeue", () => {
    const s = build("kit.dataStack({items: ['a', 'b', 'c'], op: 'pop'})", "dataStack").built.anchors ?? {};
    expect(s.top).toEqual(s.item2);
    expect(s.new[1]).toBeLessThan(s.item2[1]);
    const q = build("kit.queue({items: ['a', 'b', 'c'], op: 'dequeue'})", "queue").built.anchors ?? {};
    expect(q.front).toEqual(q.item2);
    expect(q.rear).toEqual(q.item3);
    expect(q.new[0]).toBeLessThan(q.item2[0]);
  });

  it("stacks bottom up and queues front to back", () => {
    const s = build("kit.dataStack({items: [1, 2, 3]})", "dataStack").built.anchors ?? {};
    expect(s.item3[1]).toBeLessThan(s.item1[1]);
    const q = build("kit.queue({items: [1, 2, 3]})", "queue").built.anchors ?? {};
    expect(q.item3[0]).toBeGreaterThan(q.item1[0]);
  });

  it("names underflow and unknown operations", () => {
    const api = assetKitApi(new Kit(measure));
    const st = api.dataStack as (o: unknown) => string;
    const qu = api.queue as (o: unknown) => string;
    expect(() => st({ items: [], op: "pop" })).toThrow(/underflow/);
    expect(() => qu({ items: ["a"], op: "dequeu" })).toThrow(/did you mean dequeue/);
    expect(() => st({ items: [1, 2, 3, 4, 5, 6, 7, 8], op: "push", value: 9 })).toThrow(/no room/);
  });
});

describe("state machine", () => {
  it("orders states breadth first from the start", () => {
    expect(order(4, 2, [{ from: 2, to: 0, label: "" }, { from: 0, to: 3, label: "" }])).toEqual([2, 0, 3, 1]);
  });

  it("places transition labels clear of every state and of each other", () => {
    for (const code of [
      "kit.stateMachine({transitions: ['Idle -> Has coin: insert coin', 'Has coin -> Has coin: insert coin', 'Has coin -> Vending: press button', 'Vending -> Idle: drink drops', 'Has coin -> Idle: refund']})",
      "kit.stateMachine({transitions: ['Red -> Green: timer', 'Green -> Yellow: timer', 'Yellow -> Red: timer']})",
    ]) {
      const { built } = build(code, "stateMachine");
      const a = built.anchors ?? {};
      const stateNames = Object.keys(a).filter((k) => /^state\d+$/.test(k)).length;
      const labels = built.texts.slice(stateNames);
      const states = built.texts.slice(0, stateNames);
      for (const l of labels) for (const s of states) expect(overlap(l.rect, s.rect, 0), `${l.text} on ${s.text}`).toBe(false);
    }
  });

  it("chooses a row for a chain and a ring otherwise", () => {
    const row = build("kit.stateMachine({transitions: ['A -> B: x', 'B -> C: y', 'C -> D: z']})", "stateMachine").built.anchors ?? {};
    expect(Math.abs(row.A[1] - row.D[1])).toBeLessThan(1);
    const ring = build("kit.stateMachine({transitions: ['A -> B: x', 'B -> C: y', 'C -> A: z']})", "stateMachine").built.anchors ?? {};
    expect(Math.abs(ring.A[1] - ring.B[1])).toBeGreaterThan(20);
  });

  it("explains bad input", () => {
    const sm = assetKitApi(new Kit(measure)).stateMachine as (o: unknown) => string;
    expect(() => sm({ transitions: ["A -> B: x"], start: "C" })).toThrow(/no state "C"/);
    expect(() => sm({ transitions: ["nonsense"] })).toThrow(/is not a transition/);
  });
});

describe("packet presets", () => {
  const bits = (p: keyof typeof PRESETS): number => PRESETS[p].filter((f) => f.kind !== "options").reduce((s, f) => s + f.size, 0);
  it("have the real header sizes", () => {
    expect(bits("ipv4")).toBe(160);
    expect(bits("tcp")).toBe(160);
    expect(bits("udp")).toBe(64);
    expect(bits("ipv6")).toBe(320);
    expect(PRESETS.ethernet.map((f) => f.size)).toEqual([6, 6, 2, 1500, 4]);
  });

  it("name the real fields in order", () => {
    expect(PRESETS.tcp.map((f) => f.name).slice(0, 4)).toEqual(["Source Port", "Destination Port", "Sequence Number", "Acknowledgment Number"]);
    expect(PRESETS.ipv4.map((f) => f.name)).toContain("Time to Live");
    expect(PRESETS.ipv4.findIndex((f) => f.name === "Source Address")).toBeLessThan(PRESETS.ipv4.findIndex((f) => f.name === "Destination Address"));
    expect(PRESETS.udp.map((f) => f.name)).toEqual(["Source Port", "Destination Port", "Length", "Checksum"]);
  });

  it("anchors fields by name and lays the 32-bit rows out in order", () => {
    const a = build("kit.packet({preset: 'ipv4'})", "packet").built.anchors ?? {};
    expect(a.ttl).toEqual(a.timeToLive);
    expect(a.version[1]).toBeLessThan(a.ttl[1]);
    expect(a.ttl[1]).toBeLessThan(a.sourceAddress[1]);
    expect(a.sourceAddress[1]).toBeLessThan(a.destinationAddress[1]);
    expect(a.sourcePort).toBeUndefined();
  });

  it("encapsulation nests outward: Ethernet header left of IP, IP left of TCP", () => {
    const a = build("kit.packet({view: 'encapsulation'})", "packet").built.anchors ?? {};
    expect(a.ethernetHeader[0]).toBeLessThan(a.ipHeader[0]);
    expect(a.ipHeader[0]).toBeLessThan(a.tcpHeader[0]);
    expect(a.trailer[0]).toBeGreaterThan(a.data[0]);
    const udp = build("kit.packet({view: 'encapsulation', transport: 'udp'})", "packet").built.anchors ?? {};
    expect(udp.udpHeader).toBeDefined();
  });

  it("explains bad input", () => {
    const pk = assetKitApi(new Kit(measure)).packet as (o: unknown) => string;
    expect(() => pk({ preset: "tcpp" })).toThrow(/did you mean tcp/);
    expect(() => pk({ fields: [{ name: "X" }] })).toThrow(/needs a size/);
    expect(() => pk({ fields: [{ name: "X", bits: 3 }, { name: "Y", bytes: 2 }] })).toThrow(/not a mix/);
  });
});
