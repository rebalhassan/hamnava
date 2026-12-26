// A stack (last in, first out): items in an open-topped bin, the top marked, push or pop shown moving.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import type { Kit } from "../../../kit";
import { linear } from "./linear";

export const card: AssetCard = {
  id: "data-stack",
  call: "kit.dataStack",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A stack data structure (last in, first out): items piled in a bin, the top marked, push or pop animated.",
  aliases: ["stack", "lifo", "last in first out", "call stack", "push and pop", "undo stack", "stack data structure", "stack overflow"],
  answers: [
    "how does the undo button remember what I did",
    "what is a call stack in programming",
    "why is a stack called last in first out",
    "how does my browser's back button work",
  ],
  anchors: [
    { name: "top", note: "the top item (after the operation)" },
    { name: "bottom", note: "the floor of the stack, under the first item pushed" },
    { name: "item1", note: "items by number from the bottom, as listed" },
    { name: "new", note: "with push or pop: the item that moved" },
    { name: "op", note: "with an op: the middle of the operation's arrow" },
  ],
  params: [
    { name: "items", note: "0 to 8 short items, bottom first: the last one is the top" },
    { name: "op", note: "'push', 'pop' or 'peek': shows that one operation happening" },
    { name: "value", note: "what push adds" },
    { name: "items count", note: "at most 8, or 7 when pushing", range: [0, 8] },
  ],
  facts: "Push adds on top; pop removes the top, the item pushed most recently (LIFO); peek reads the top without removing it. Popping an empty stack is an underflow.",
  example: "const s = kit.dataStack({items: ['main()', 'drawPage()', 'drawImage()'], op: 'push', value: 'loadFile()'}); kit.leader('the function running now', s + '.top')",
};

export function dataStack(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  return linear("stack", kit, o, more);
}

export const asset: Asset2d = {
  card,
  build: dataStack,
  gallery: [
    "kit.dataStack({items: ['type H', 'type i', 'bold'], op: 'pop'}); kit.caption('Undo takes back the most recent change first')",
    "kit.dataStack({items: [], op: 'push', value: 7, slot: 'left'}); kit.dataStack({items: [1, 2, 3, 4, 5, 6, 7, 8], slot: 'center'}); kit.dataStack({items: ['x', 'y'], op: 'peek', slot: 'right'})",
    "const s = kit.dataStack({items: ['google.com', 'news.com', 'news.com/story'], op: 'pop', slot: 'left-half'}); kit.leader('the page you go back to', s + '.top'); kit.leader('the page you leave', s + '.new'); kit.leader('where you started', s + '.item1')",
  ],
};
