import { type Deps, error, readBounded, RESERVE_ERRORS } from "./handler.ts";
import { EMPTY_METER } from "./metering.ts";

/** Matches the app's per-reply speech limit (`hamnava-audio` text.rs). */
export const MAX_VOICE_CHARS = 4000;
const MAX_VOICE_BODY_BYTES = 64 * 1024;

/** Unicode code points, which is what the speech provider bills. */
export function codePoints(text: string): number {
  let count = 0;
  for (const _ of text) count++;
  return count;
}

/** Exact cost in micro-USD, rounded up: ceil(chars × price / 1000). */
export function voiceCostMicros(chars: number, microsPerKchar: number): number {
  if (!Number.isSafeInteger(chars) || chars < 0) throw new RangeError("Invalid character count");
  if (!Number.isSafeInteger(microsPerKchar) || microsPerKchar <= 0) throw new RangeError("Invalid voice price");
  const cost = Number((BigInt(chars) * BigInt(microsPerKchar) + 999n) / 1000n);
  if (!Number.isSafeInteger(cost)) throw new RangeError("Voice cost exceeds safe range");
  return cost;
}

const unavailable = () => error(502, "overloaded_error", "Voice is temporarily unavailable.");

/** `POST /proxy/voice` with `{ "text": string }`: metered speech for a signed-in user. */
export async function handleVoice(req: Request, user: string, deps: Deps): Promise<Response> {
  const raw = await readBounded(req, MAX_VOICE_BODY_BYTES);
  if (raw === null) return error(413, "invalid_request_error", "Request too large.");
  let parsed: unknown;
  try { parsed = JSON.parse(raw); } catch { return error(400, "invalid_request_error", "Body must be JSON."); }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return error(400, "invalid_request_error", "text required.");
  }
  const keys = Object.keys(parsed);
  const text = (parsed as { text?: unknown }).text;
  if (keys.length !== 1 || keys[0] !== "text" || typeof text !== "string") {
    return error(400, "invalid_request_error", "Only {\"text\"} is accepted.");
  }
  const chars = codePoints(text);
  if (chars === 0 || chars > MAX_VOICE_CHARS) {
    return error(400, "invalid_request_error", `Text must be 1 to ${MAX_VOICE_CHARS} characters.`);
  }

  const cost = voiceCostMicros(chars, deps.voiceMicrosPerKchar);
  const reservation = await deps.reserve(user, cost, "voice");
  if ("error" in reservation) return RESERVE_ERRORS[reservation.error]();
  const refund = () => deps.waitUntil(deps.settle(reservation.id, 0, EMPTY_METER, chars));

  let upstream: Response;
  try {
    upstream = await deps.voiceUpstream(text);
  } catch {
    refund();
    return unavailable();
  }
  const type = upstream.headers.get("content-type")?.toLowerCase() ?? "";
  if (!upstream.ok || !upstream.body || type.includes("json") || type.includes("html") || type.startsWith("text/")) {
    await upstream.body?.cancel().catch(() => {});
    refund();
    return unavailable();
  }
  return new Response(metered(upstream.body, reservation.id, cost, chars, deps), {
    headers: { "content-type": "application/octet-stream", "cache-control": "no-cache" },
  });
}

// The provider bills once generation starts: charge in full at the first byte,
// refund entirely if the stream ends or fails before it. Settling at the first
// byte (not the end) means a worker killed mid-stream leaves no open hold.
function metered(
  source: ReadableStream<Uint8Array>, id: string, cost: number, chars: number, deps: Deps,
): ReadableStream<Uint8Array> {
  const reader = source.getReader();
  let started = false;
  let settled = false;
  let cancelled = false;
  const settle = () => {
    if (settled) return;
    settled = true;
    deps.waitUntil(deps.settle(id, started ? cost : 0, EMPTY_METER, chars));
  };
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      try {
        const { done, value } = await reader.read();
        if (cancelled) return;
        if (done) {
          settle();
          controller.close();
          return;
        }
        if (value.length > 0 && !started) {
          started = true;
          settle();
        }
        controller.enqueue(value);
      } catch (err) {
        settle();
        if (!cancelled) controller.error(err);
      }
    },
    cancel(reason) {
      cancelled = true;
      settle();
      return reader.cancel(reason);
    },
  });
}
