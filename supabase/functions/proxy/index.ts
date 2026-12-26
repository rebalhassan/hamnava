import { createClient } from "@supabase/supabase-js";
import { type Deps, handle, type ModelChoice, type ReserveError } from "./handler.ts";

function env(name: string): string {
  const value = Deno.env.get(name);
  if (!value) throw new Error(`${name} is not set`);
  return value;
}

/** Integer micro-USD; a bad deployment must never make free or negative-cost calls. */
function price(name: string): number {
  const value = Number(env(name));
  if (!Number.isSafeInteger(value) || value <= 0) throw new Error(`${name} must be a positive integer`);
  return value;
}

function modelChoice(prefix: string): ModelChoice {
  return {
    model: env(`${prefix}MODEL`),
    prices: {
      inputPerMtok: price(`${prefix}INPUT_MICROS_PER_MTOK`),
      outputPerMtok: price(`${prefix}OUTPUT_MICROS_PER_MTOK`),
    },
  };
}

const admin = createClient(env("SUPABASE_URL"), env("SUPABASE_SERVICE_ROLE_KEY"), {
  auth: { persistSession: false },
});
const KNOWN: ReserveError[] = ["insufficient_credits", "rate_limited", "too_many_open", "not_activated"];

const deps: Deps = {
  async userFromJwt(jwt) {
    const { data, error } = await admin.auth.getUser(jwt);
    return error || !data.user?.email_confirmed_at ? null : data.user.id;
  },
  async reserve(user, micros, kind) {
    const { data, error } = await admin.rpc("reserve_credits", { p_user: user, p_micros: micros, p_kind: kind });
    if (error) {
      const known = KNOWN.find((k) => error.message.includes(k));
      if (known) return { error: known };
      throw new Error("reserve failed");
    }
    return { id: data as string };
  },
  async settle(id, charge, meter, characters) {
    const { error } = await admin.rpc("settle_credits", {
      p_reservation: id, p_charge: charge, p_input: meter.input, p_output: meter.output,
      p_characters: characters ?? null,
    });
    // An unsettled reservation stays fully charged; log the id (no PII) for follow-up.
    if (error) console.error("settle failed", id);
  },
  upstream: (body) =>
    fetch("https://api.anthropic.com/v1/messages", {
      method: "POST",
      headers: {
        "x-api-key": env("ANTHROPIC_API_KEY"),
        "anthropic-version": "2023-06-01",
        "content-type": "application/json",
      },
      body,
      redirect: "error",
      signal: AbortSignal.timeout(120_000),
    }),
  waitUntil: (work) => EdgeRuntime.waitUntil(work),
  // Only the pooled connection matters: no key is sent and the answer is ignored.
  warm: () => {
    fetch("https://api.anthropic.com/", { method: "HEAD", redirect: "manual", signal: AbortSignal.timeout(10_000) })
      .then((res) => res.body?.cancel())
      .catch(() => {});
  },
  text: modelChoice("CREDITS_"),
  vision: modelChoice("CREDITS_VISION_"),
  // Bound only the wait for response headers: the body is read at playback
  // speed, so a total deadline would cut long replies mid-sentence.
  voiceUpstream: async (text) => {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), 30_000);
    try {
      return await fetch(
        `https://api.elevenlabs.io/v1/text-to-speech/${encodeURIComponent(env("CREDITS_VOICE_ID"))}/stream?output_format=pcm_24000`,
        {
          method: "POST",
          headers: { "xi-api-key": env("ELEVENLABS_API_KEY"), "content-type": "application/json" },
          body: JSON.stringify({ text, model_id: env("CREDITS_VOICE_MODEL") }),
          redirect: "error",
          signal: abort.signal,
        },
      );
    } finally {
      clearTimeout(timer);
    }
  },
  voiceMicrosPerKchar: price("CREDITS_VOICE_MICROS_PER_KCHAR"),
  searchUpstream: (query) =>
    fetch("https://api.tavily.com/search", {
      method: "POST",
      headers: { authorization: `Bearer ${env("TAVILY_API_KEY")}`, "content-type": "application/json" },
      body: JSON.stringify({ query, max_results: 8, search_depth: "basic" }),
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
    }),
  searchPriceMicros: price("SEARCH_PRICE_MICRO_USD"),
  maxTokensCap: Number(Deno.env.get("CREDITS_MAX_TOKENS") ?? "16000"),
};

// Fail at startup, not on the first voice request, when voice is misconfigured.
for (const name of ["ELEVENLABS_API_KEY", "CREDITS_VOICE_ID", "CREDITS_VOICE_MODEL", "TAVILY_API_KEY"]) env(name);

if (!Number.isSafeInteger(deps.maxTokensCap) || deps.maxTokensCap < 1 || deps.maxTokensCap > 64000) {
  throw new Error("Invalid starter-credits token cap");
}

Deno.serve((req) => handle(req, deps));
