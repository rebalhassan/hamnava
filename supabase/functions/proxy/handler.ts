import { handleSearch } from "./search.ts";
import { handleVoice } from "./voice.ts";
import { cancelledMicros, costMicros, EMPTY_METER, foldEvent, type Meter, type Prices, reserveMicros } from "./metering.ts";

export type ReserveError = "insufficient_credits" | "rate_limited" | "too_many_open" | "not_activated";
export type ReservationKind = "chat" | "voice" | "search";

/** A server-chosen model and its prices. */
export interface ModelChoice {
  model: string;
  prices: Prices;
}

export interface Deps {
  userFromJwt(jwt: string): Promise<string | null>;
  reserve(user: string, micros: number, kind: ReservationKind): Promise<{ id: string } | { error: ReserveError }>;
  settle(id: string, chargeMicros: number, meter: Meter, characters?: number): Promise<void>;
  upstream(body: string): Promise<Response>;
  waitUntil(work: Promise<unknown>): void;
  /** Opens a provider connection ahead of the request; never fails and is never awaited. */
  warm(): void;
  /** Text-only requests. */
  text: ModelChoice;
  /** Requests carrying the single admitted screenshot. */
  vision: ModelChoice;
  /** Streams PCM for `text` from the server's fixed voice and model. */
  voiceUpstream(text: string): Promise<Response>;
  /** Voice price in integer micro-USD per 1,000 characters. */
  voiceMicrosPerKchar: number;
  /** Runs one web search on the server's Tavily key; returns Tavily's raw response. */
  searchUpstream(query: string): Promise<Response>;
  /** Flat price of one search in integer micro-USD. */
  searchPriceMicros: number;
  maxTokensCap: number;
}

const MAX_BODY_BYTES = 4 * 1024 * 1024;
/** The size the client promises its still-arriving body will not exceed. */
const RESERVE_BYTES_HEADER = "x-hamnava-reserve-bytes";
const MAX_CACHE_MARKERS = 2;
const FORWARDED_KEYS = ["system", "messages", "tools"] as const;

export function error(status: number, type: string, message: string, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify({ type: "error", error: { type, message } }), {
    status,
    headers: { "content-type": "application/json", ...headers },
  });
}

export const RESERVE_ERRORS: Record<ReserveError, () => Response> = {
  insufficient_credits: () => error(402, "credits_exhausted", "Out of starter credits."),
  rate_limited: () => error(429, "rate_limit_error", "Too many requests.", { "retry-after": "60" }),
  too_many_open: () => error(429, "rate_limit_error", "Another request is still running.", { "retry-after": "5" }),
  not_activated: () => error(403, "credits_not_enabled", "Starter credits are off."),
};

export async function handle(req: Request, deps: Deps): Promise<Response> {
  try { return await handleRequest(req, deps); }
  catch { return error(502, "overloaded_error", "Starter credits are temporarily unavailable."); }
}

/** The whole body, or null past `limit`. Aborting `signal` stops reading early. */
export async function readBounded(req: Request, limit = MAX_BODY_BYTES, signal?: AbortSignal): Promise<string | null> {
  const reader = req.body?.getReader();
  if (!reader) return "";
  const stop = () => void reader.cancel().catch(() => {});
  signal?.addEventListener("abort", stop);
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > limit) { await reader.cancel(); return null; }
      chunks.push(value);
    }
  } finally {
    signal?.removeEventListener("abort", stop);
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
  return new TextDecoder().decode(bytes);
}

/** The default short-lived cache only: a longer `ttl` costs more than the meter prices. */
function isCacheMarker(value: unknown): boolean {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === 1 && (value as { type?: unknown }).type === "ephemeral";
}

// Only the app's text + one inline screenshot contract is admitted. Documents
// and remote images have costs not bounded by serialized bytes. Cache markers
// are admitted where the app sets them: system text blocks and the screenshot.
function imageCount(body: Record<string, unknown>): number | null {
  let images = 0;
  let markers = 0;
  const blocks = (content: unknown, isSystem: boolean): boolean => {
    if (typeof content === "string") return true;
    if (!Array.isArray(content)) return false;
    return content.every((block: unknown) => {
      if (!block || typeof block !== "object") return false;
      const b = block as Record<string, unknown>;
      if ("cache_control" in b) {
        const allowed = b.type === (isSystem ? "text" : "image") && isCacheMarker(b.cache_control);
        if (!allowed || ++markers > MAX_CACHE_MARKERS) return false;
      }
      if (b.type === "text") return typeof b.text === "string";
      if (b.type !== "image" || isSystem || ++images > 1) return false;
      const source = b.source as Record<string, unknown> | undefined;
      return source?.type === "base64" && typeof source.data === "string" && !("cache_control" in source) &&
        ["image/jpeg", "image/png", "image/gif", "image/webp"].includes(String(source.media_type));
    });
  };
  if ("cache_control" in body) return null;
  if (body.system !== undefined && !blocks(body.system, true)) return null;
  if (!(body.messages as unknown[]).every((message: unknown) => {
    if (!message || typeof message !== "object") return false;
    const m = message as Record<string, unknown>;
    return (m.role === "user" || m.role === "assistant") && !("cache_control" in m) && blocks(m.content, false);
  })) return null;
  if (Array.isArray(body.tools) && body.tools.some((t) => t && typeof t === "object" && "cache_control" in t)) return null;
  return images;
}

async function handleRequest(req: Request, deps: Deps): Promise<Response> {
  if (req.method !== "POST") return error(405, "invalid_request_error", "POST only.");
  const jwt = req.headers.get("authorization")?.match(/^Bearer\s+(\S+)$/i)?.[1] ?? "";
  if (!jwt) return signInAgain();
  const path = new URL(req.url).pathname;
  const sideRoute = path.endsWith("/voice") ? handleVoice : path.endsWith("/search") ? handleSearch : null;
  if (sideRoute) {
    const user = await deps.userFromJwt(jwt);
    return user ? sideRoute(req, user, deps) : signInAgain();
  }
  const admitted = await admit(req, jwt, deps);
  if (admitted instanceof Response) return admitted;
  const { id, forwarded, bounds } = admitted;

  let upstream: Response;
  try {
    upstream = await deps.upstream(forwarded);
  } catch {
    deps.waitUntil(deps.settle(id, 0, EMPTY_METER));
    return error(502, "overloaded_error", "The model provider is unreachable.");
  }
  if (!upstream.ok || !upstream.body) {
    deps.waitUntil(deps.settle(id, 0, EMPTY_METER));
    return new Response(await upstream.text(), {
      status: upstream.status,
      headers: { "content-type": "application/json" },
    });
  }
  return new Response(metered(upstream.body, id, bounds, deps), {
    headers: { "content-type": "text/event-stream", "cache-control": "no-cache" },
  });
}

const signInAgain = () => error(401, "authentication_error", "Sign in again.");
const tooLarge = () => error(413, "invalid_request_error", "Request too large.");

function declaredBytes(req: Request): number | null {
  const value = req.headers.get(RESERVE_BYTES_HEADER) ?? "";
  return /^[1-9]\d*$/.test(value) && Number(value) <= MAX_BODY_BYTES ? Number(value) : null;
}

/**
 * Checks the user, reads the body and holds the credits. Auth always overlaps
 * the body. A client that declares its body size also gets the credits held and
 * a provider connection opened meanwhile, so nothing is left to wait for when
 * its last bytes arrive. Unless this returns a prepared request, any early hold
 * has been refunded.
 */
async function admit(req: Request, jwt: string, deps: Deps): Promise<Prepared & { id: string } | Response> {
  const declared = declaredBytes(req);
  const stopReading = new AbortController();
  let refundable: string | null = null;
  try {
    const auth = deps.userFromJwt(jwt);
    const body = readBounded(req, declared ?? MAX_BODY_BYTES, stopReading.signal);
    body.catch(() => {}); // Awaited below, unless an earlier failure answers first.
    const user = await auth;
    if (!user) return signInAgain();

    let earlyMicros = 0;
    if (declared !== null) {
      deps.warm();
      earlyMicros = Math.max(...[deps.text, deps.vision].map(({ prices }) => reserveMicros(declared, deps.maxTokensCap, prices, 1)));
      const early = await deps.reserve(user, earlyMicros, "chat");
      if ("error" in early) return RESERVE_ERRORS[early.error]();
      refundable = early.id;
    }

    const raw = await body;
    if (raw === null) return tooLarge();
    const prepared = prepare(raw, deps);
    if (prepared instanceof Response) return prepared;
    if (refundable !== null) {
      // Re-serializing can grow a body past its declaration: never send it under-reserved.
      if (prepared.bounds.reserved > earlyMicros) return tooLarge();
      const id = refundable;
      refundable = null;
      return { ...prepared, id };
    }
    const reservation = await deps.reserve(user, prepared.bounds.reserved, "chat");
    if ("error" in reservation) return RESERVE_ERRORS[reservation.error]();
    return { ...prepared, id: reservation.id };
  } finally {
    stopReading.abort();
    if (refundable !== null) deps.waitUntil(deps.settle(refundable, 0, EMPTY_METER));
  }
}

interface Prepared {
  forwarded: string;
  bounds: Bounds;
}

/** Validates the client's body and rebuilds it for the server-chosen model. */
function prepare(raw: string, deps: Deps): Prepared | Response {
  let parsed: Record<string, unknown>;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return error(400, "invalid_request_error", "Body must be JSON.");
  }
  if (typeof parsed !== "object" || parsed === null || !Array.isArray(parsed.messages)) {
    return error(400, "invalid_request_error", "messages is required.");
  }
  if (parsed.tools !== undefined && (!Array.isArray(parsed.tools) || parsed.tools.some((tool: unknown) =>
    !tool || typeof tool !== "object" || ("type" in tool && tool.type !== "custom")))) {
    return error(400, "invalid_request_error", "Only client-defined tools are supported.");
  }
  const images = imageCount(parsed);
  if (images === null) return error(400, "invalid_request_error", "Only text and one inline screenshot, with default cache markers on the system prompt or screenshot, are supported.");
  const requested = typeof parsed.max_tokens === "number" && Number.isFinite(parsed.max_tokens) && parsed.max_tokens >= 1
    ? Math.floor(parsed.max_tokens)
    : deps.maxTokensCap;
  const maxTokens = Math.min(requested, deps.maxTokensCap);
  const { model, prices } = images > 0 ? deps.vision : deps.text;
  const body: Record<string, unknown> = { model, max_tokens: maxTokens, stream: true };
  for (const key of FORWARDED_KEYS) if (parsed[key] !== undefined) body[key] = parsed[key];
  const forwarded = JSON.stringify(body);
  const bytes = new TextEncoder().encode(forwarded).length;
  return {
    forwarded,
    bounds: {
      reserved: reserveMicros(bytes, maxTokens, prices, images),
      inputEstimate: reserveMicros(bytes, 0, prices, images),
      maxTokens,
      prices,
    },
  };
}
/** What one admitted request can cost. */
interface Bounds {
  reserved: number;
  inputEstimate: number;
  maxTokens: number;
  prices: Prices;
}

function metered(source: ReadableStream<Uint8Array>, id: string, bounds: Bounds, deps: Deps): ReadableStream<Uint8Array> {
  const { reserved, inputEstimate, maxTokens, prices } = bounds;
  const reader = source.getReader();
  const decoder = new TextDecoder();
  let meter: Meter = { ...EMPTY_METER };
  let cancelled = false;
  let inputKnown = false;
  let outputKnown = false;
  let pending = "";
  let settled = false;
  const settle = (charge: number) => {
    if (settled) return;
    settled = true;
    deps.waitUntil(deps.settle(id, charge, meter));
  };
  const scan = (text: string) => {
    pending += text;
    if (pending.length > 1024 * 1024) throw new Error("Upstream SSE event too large");
    let newline: number;
    while ((newline = pending.indexOf("\n")) >= 0) {
      const line = pending.slice(0, newline).trim();
      pending = pending.slice(newline + 1);
      if (line.startsWith("data:")) {
        const data = line.slice(5).trim();
        const next = foldEvent(meter, data);
        let type: unknown;
        try { type = (JSON.parse(data) as { type?: unknown } | null)?.type; } catch { /* Non-JSON data has no usage. */ }
        if (type === "message_start") inputKnown = next !== meter;
        if (type === "message_delta") outputKnown = next !== meter;
        meter = next;
      }
    }
  };
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      try {
        const { done, value } = await reader.read();
        if (cancelled) return;
        if (done) {
          scan(decoder.decode() + "\n");
          // Refund only with a complete stream and valid input/final-output usage.
          settle(meter.complete && inputKnown && outputKnown ? Math.min(reserved, costMicros(meter, prices)) : reserved);
          controller.close();
          return;
        }
        scan(decoder.decode(value, { stream: true }));
        controller.enqueue(value);
      } catch (err) {
        settle(reserved);
        if (!cancelled) controller.error(err);
      }
    },
    cancel(reason) {
      cancelled = true;
      let charge = reserved;
      try {
        charge = cancelledMicros(meter, inputKnown, reserved, inputEstimate, maxTokens, prices);
      } catch { /* Usage too large to price keeps the whole reservation. */ }
      settle(charge);
      return reader.cancel(reason);
    },
  });
}
