// A queue (first in, first out): items in an open pipe, front and rear marked, enqueue or dequeue shown moving.
import type { Asset2d } from "../../asset";
import type { AssetCard } from "../../card";
import type { Kit } from "../../../kit";
import { linear } from "./linear";

export const card: AssetCard = {
  id: "queue",
  call: "kit.queue",
  mode: "2d",
  kind: "part",
  domain: "computing",
  summary: "A queue data structure (first in, first out): items in a line, front and rear marked, enqueue or dequeue animated.",
  aliases: ["queue", "fifo", "first in first out", "enqueue and dequeue", "print queue", "message queue", "waiting line", "buffer", "job queue"],
  answers: [
    "how does a printer decide which document to print first",
    "what does first in first out mean",
    "how do computers handle requests waiting in line",
    "what is the difference between a stack and a queue",
  ],
  anchors: [
    { name: "front", note: "the item served next (after the operation)" },
    { name: "rear", note: "the item that joined last" },
    { name: "item1", note: "items by number from the front, as listed" },
    { name: "new", note: "with enqueue or dequeue: the item that moved" },
    { name: "op", note: "with an op: the middle of the operation's arrow" },
  ],
  params: [
    { name: "items", note: "0 to 7 short items, front first" },
    { name: "op", note: "'enqueue' (joins at the rear), 'dequeue' (leaves from the front) or 'peek'" },
    { name: "value", note: "what enqueue adds" },
    { name: "items count", note: "at most 7, or 6 when enqueueing", range: [0, 7] },
  ],
  facts: "Enqueue adds at the rear; dequeue removes from the front, the item that has waited longest (FIFO); peek reads the front without removing it.",
  example: "const q = kit.queue({items: ['report.pdf', 'photo.jpg', 'essay.docx'], op: 'enqueue', value: 'ticket.pdf'}); kit.leader('printing now', q + '.front')",
};

export function queue(kit: Kit, o: unknown = {}, more: unknown = {}): string {
  return linear("queue", kit, o, more);
}

export const asset: Asset2d = {
  card,
  build: queue,
  gallery: [
    "kit.queue({items: ['Ann', 'Ben', 'Cal', 'Dee'], op: 'dequeue'}); kit.caption('The first to arrive is the first served')",
    "kit.queue({items: [], op: 'enqueue', value: 'job 1', slot: 'top-left'}); kit.queue({items: [3, 1, 4, 1, 5, 9, 2], slot: 'bottom-left'}); kit.queue({items: ['only'], op: 'peek', slot: 'right-half'})",
    "const q = kit.queue({items: ['click', 'key A', 'key B', 'scroll'], op: 'dequeue', slot: 'top-right'}); kit.leader('handled first', q + '.new'); kit.leader('next in line', q + '.front'); kit.leader('just arrived', q + '.rear')",
  ],
};
