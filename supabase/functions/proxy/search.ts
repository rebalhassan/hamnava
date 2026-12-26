import { type Deps, error, readBounded, RESERVE_ERRORS } from "./handler.ts";
import { EMPTY_METER } from "./metering.ts";
import { codePoints } from "./voice.ts";

/** Matches the app's `web_search.query` cap (`hamnava-agent` tool.rs). */
export const MAX_SEARCH_QUERY = 300;
/** Matches `hamnava-tools` search.rs `MAX_HITS`. */
export const MAX_HITS = 8;
/** Matches `hamnava-tools` search.rs `MAX_SNIPPET_CHARS`. */
export const MAX_SNIPPET = 300;
const MAX_SEARCH_BODY_BYTES = 4 * 1024;

interface Hit {
  title: string;
  url: string;
  snippet: string;
}

const unavailable = () => error(502, "overloaded_error", "Search is temporarily unavailable.");

function clip(text: string, max: number): string {
  let out = "";
  let count = 0;
  for (const ch of text) {
    if (count === max) break;
    out += ch;
    count++;
  }
  return out;
}

function isWebUrl(url: string): boolean {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

/** Tavily's `{ results: [{ title, url, content }] }` as hits, or `null` for any other shape. */
export function tavilyHits(body: unknown): Hit[] | null {
  if (!body || typeof body !== "object" || !Array.isArray((body as { results?: unknown }).results)) {
    return null;
  }
  const hits: Hit[] = [];
  for (const result of (body as { results: unknown[] }).results) {
    if (hits.length === MAX_HITS) break;
    if (!result || typeof result !== "object") continue;
    const { title, url, content } = result as Record<string, unknown>;
    if (typeof url !== "string" || !isWebUrl(url)) continue;
    hits.push({
      title: typeof title === "string" ? clip(title, MAX_SNIPPET) : "",
      url,
      snippet: typeof content === "string" ? clip(content, MAX_SNIPPET) : "",
    });
  }
  return hits;
}

/** `POST /proxy/search` with `{ "query": string }`: one metered web search for a signed-in user. */
export async function handleSearch(req: Request, user: string, deps: Deps): Promise<Response> {
  const raw = await readBounded(req, MAX_SEARCH_BODY_BYTES);
  if (raw === null) return error(413, "invalid_request_error", "Request too large.");
  let parsed: unknown;
  try { parsed = JSON.parse(raw); } catch { return error(400, "invalid_request_error", "Body must be JSON."); }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return error(400, "invalid_request_error", "query required.");
  }
  const keys = Object.keys(parsed);
  const query = (parsed as { query?: unknown }).query;
  if (keys.length !== 1 || keys[0] !== "query" || typeof query !== "string") {
    return error(400, "invalid_request_error", "Only {\"query\"} is accepted.");
  }
  const chars = codePoints(query);
  if (query.trim() === "" || chars > MAX_SEARCH_QUERY) {
    return error(400, "invalid_request_error", `Query must be 1 to ${MAX_SEARCH_QUERY} characters.`);
  }

  const price = deps.searchPriceMicros;
  const reservation = await deps.reserve(user, price, "search");
  if ("error" in reservation) return RESERVE_ERRORS[reservation.error]();
  const settle = (charge: number) => deps.waitUntil(deps.settle(reservation.id, charge, EMPTY_METER, chars));

  let hits: Hit[] | null = null;
  try {
    const upstream = await deps.searchUpstream(query);
    if (upstream.ok) {
      hits = tavilyHits(await upstream.json());
    } else {
      await upstream.body?.cancel().catch(() => {});
    }
  } catch {
    hits = null;
  }
  if (hits === null) {
    settle(0);
    return unavailable();
  }
  settle(price);
  return new Response(JSON.stringify({ hits }), {
    headers: { "content-type": "application/json", "cache-control": "no-store" },
  });
}
