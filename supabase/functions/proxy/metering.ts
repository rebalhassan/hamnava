/** Prices in integer micro-USD per million tokens. */
export interface Prices {
  inputPerMtok: number;
  outputPerMtok: number;
}

/** Running token usage of one streamed reply. */
export interface Meter {
  /** Every input token, cached or not. */
  input: number;
  /** The part of `input` written to the prompt cache. */
  cacheWrite: number;
  /** The part of `input` read from the prompt cache. */
  cacheRead: number;
  output: number;
  /** UTF-8 bytes of reply content streamed so far. */
  outputBytes: number;
  complete: boolean;
}

export const EMPTY_METER: Readonly<Meter> = Object.freeze({
  input: 0, cacheWrite: 0, cacheRead: 0, output: 0, outputBytes: 0, complete: false,
});
const OVERHEAD_TOKENS = 2_000;

function integer(value: number): bigint {
  if (!Number.isSafeInteger(value) || value < 0) throw new RangeError("Invalid metering amount");
  return BigInt(value);
}

/**
 * Exact integer arithmetic, rounding up to whole micros. The provider's default
 * (5-minute) cache bills writes at 5/4 and reads at 1/10 of the input price, so
 * tokens are weighted in twentieths: 20 plain, 25 written, 2 read.
 */
export function costMicros(meter: Meter, prices: Prices): number {
  const cacheWrite = integer(meter.cacheWrite);
  const cacheRead = integer(meter.cacheRead);
  const plain = integer(meter.input) - cacheWrite - cacheRead;
  if (plain < 0n) throw new RangeError("Cached tokens exceed the input");
  const cost = ((plain * 20n + cacheWrite * 25n + cacheRead * 2n) * integer(prices.inputPerMtok) +
    integer(meter.output) * 20n * integer(prices.outputPerMtok) + 19_999_999n) / 20_000_000n;
  const amount = Number(cost);
  if (!Number.isSafeInteger(amount)) throw new RangeError("Metering amount exceeds safe range");
  return amount;
}

/** Upper bound based on serialized input bytes plus provider framing, all billed as a cache write. */
export function reserveMicros(bodyBytes: number, maxTokens: number, prices: Prices, images = 0): number {
  integer(bodyBytes);
  integer(images);
  // Anthropic resizes a supported screenshot to <= 1,568 image tokens.
  // Keep a separate 2,000-token allowance: compressed bytes are not tokens.
  const input = bodyBytes + OVERHEAD_TOKENS + images * 2_000;
  return costMicros({ ...EMPTY_METER, input, cacheWrite: input, output: maxTokens }, prices);
}

/**
 * Charge for a reply the client stopped reading. The provider reports output
 * only at the end, so streamed bytes stand in for tokens (a token is never
 * shorter than a byte). Before any usage arrives, only the input is charged.
 */
export function cancelledMicros(
  meter: Meter, inputKnown: boolean, reserved: number, inputEstimateMicros: number, maxTokens: number, prices: Prices,
): number {
  if (!inputKnown) return Math.min(reserved, inputEstimateMicros);
  const output = Math.min(maxTokens, Math.max(meter.output, meter.outputBytes));
  return Math.min(reserved, costMicros({ ...meter, output }, prices));
}

const TOKEN_FIELDS = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"] as const;
type TokenUsage = Partial<Record<typeof TOKEN_FIELDS[number], number>>;

function usage(value: unknown): TokenUsage | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  // Anthropic also sends nonnumeric metadata (e.g. service_tier and nested
  // cache statistics). Validate token counters without rejecting that metadata.
  if (!TOKEN_FIELDS.every((key) => {
    const n = record[key];
    return n === undefined || (typeof n === "number" && Number.isSafeInteger(n) && n >= 0);
  })) return null;
  return record as TokenUsage;
}

function contentBytes(delta: unknown): number {
  if (!delta || typeof delta !== "object") return 0;
  const { text, thinking, partial_json } = delta as Record<string, unknown>;
  let bytes = 0;
  for (const part of [text, thinking, partial_json]) {
    if (typeof part === "string") bytes += new TextEncoder().encode(part).length;
  }
  return bytes;
}

/** Folds one Anthropic SSE data payload; malformed usage never reduces a charge. */
export function foldEvent(meter: Meter, data: string): Meter {
  let parsed: unknown;
  try { parsed = JSON.parse(data); } catch { return meter; }
  if (!parsed || typeof parsed !== "object") return meter;
  const event = parsed as { type?: string; message?: { usage?: unknown }; usage?: unknown; delta?: unknown };
  if (event.type === "message_start") {
    const u = usage(event.message?.usage);
    if (u?.input_tokens === undefined) return meter;
    const cacheWrite = u.cache_creation_input_tokens ?? 0;
    const cacheRead = u.cache_read_input_tokens ?? 0;
    const input = u.input_tokens + cacheWrite + cacheRead;
    if (!Number.isSafeInteger(input)) return meter;
    return { ...meter, input, cacheWrite, cacheRead, output: u.output_tokens ?? meter.output };
  }
  if (event.type === "message_delta") {
    const u = usage(event.usage);
    return u?.output_tokens !== undefined ? { ...meter, output: Math.max(meter.output, u.output_tokens) } : meter;
  }
  if (event.type === "content_block_delta") {
    const bytes = contentBytes(event.delta);
    return bytes > 0 ? { ...meter, outputBytes: meter.outputBytes + bytes } : meter;
  }
  return event.type === "message_stop" ? { ...meter, complete: true } : meter;
}
