// An asset card: what the model is told about one asset, and the text retrieval embeds to find it.
// Rust reads every card from the generated catalog.json (see catalog.test.ts).

export const DOMAINS = ["general", "biology", "chemistry", "physics", "electronics", "mechanics", "computing", "earth", "space", "math", "economics"] as const;
export type Domain = typeof DOMAINS[number];

export interface AssetCard {
  /** Lowercase kebab, unique; no two ids may differ only by case. */
  id: string;
  /** "kit.<camelCase id>" for 2d, "kit3d.<camelCase id>" for 3d. */
  call: string;
  mode: "2d" | "3d";
  kind: "part" | "board" | "asset" | "scene" | "mechanism";
  domain: Domain;
  /** One line: what it is. */
  summary: string;
  /** Other names people use for it. */
  aliases: string[];
  /** 2-4 everyday questions it answers. */
  answers: string[];
  /** Named spots a leader or arrow can point at as "id.anchor". */
  anchors: { name: string; note: string }[];
  params: { name: string; note: string; range?: [number, number]; default?: string }[];
  facts?: string;
  /** One short, working call. */
  example: string;
}

const KEBAB = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
const KINDS = ["part", "board", "asset", "scene", "mechanism"];
const MAX_SUMMARY = 120;

/** "four-stroke-engine" as "fourStrokeEngine". */
export function camel(id: string): string {
  return id.replace(/-([a-z0-9])/g, (_, c: string) => c.toUpperCase());
}

/** What is wrong with `c` on its own, or [] when it is valid. */
export function validateCard(c: AssetCard): string[] {
  const out: string[] = [];
  if (!KEBAB.test(c.id)) out.push(`${c.id}: id must be lowercase kebab case`);
  if (c.mode !== "2d" && c.mode !== "3d") out.push(`${c.id}: mode must be 2d or 3d`);
  const want = `${c.mode === "3d" ? "kit3d" : "kit"}.${camel(c.id)}`;
  if (c.call !== want) out.push(`${c.id}: call must be ${want}`);
  if (!KINDS.includes(c.kind)) out.push(`${c.id}: kind must be one of ${KINDS.join(", ")}`);
  if (!(DOMAINS as readonly string[]).includes(c.domain)) out.push(`${c.id}: unknown domain ${c.domain}`);
  if (!c.summary || c.summary.length > MAX_SUMMARY || c.summary.includes("\n")) out.push(`${c.id}: summary must be one line of at most ${MAX_SUMMARY} characters`);
  if (c.answers.length < 2 || c.answers.length > 4) out.push(`${c.id}: answers must have 2 to 4 questions`);
  for (const p of c.params) {
    if (p.range && !(p.range[0] < p.range[1])) out.push(`${c.id}: param ${p.name} range must be [min, max] with min < max`);
  }
  if (!c.example.trim()) out.push(`${c.id}: example is empty`);
  return out;
}

/** Problems across all cards: duplicate ids, including ids equal apart from case. */
export function validateSet(cards: readonly AssetCard[]): string[] {
  const seen = new Map<string, string>();
  const out: string[] = [];
  for (const c of cards) {
    const key = c.id.toLowerCase();
    const before = seen.get(key);
    if (before !== undefined) out.push(`${c.id}: clashes with ${before}`);
    seen.set(key, c.id);
  }
  return out;
}
