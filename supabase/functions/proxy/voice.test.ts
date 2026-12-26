import { assert, assertEquals, assertThrows } from "@std/assert";
import { type Deps, handle } from "./handler.ts";
import { codePoints, MAX_VOICE_CHARS, voiceCostMicros } from "./voice.ts";

const PCM = new Uint8Array([1, 2, 3, 4, 5, 6]);

function audio(chunks: Uint8Array[] = [PCM.slice(0, 3), PCM.slice(3)], type = "audio/pcm"): Response {
  let i = 0;
  return new Response(new ReadableStream<Uint8Array>({
    pull(c) { i < chunks.length ? c.enqueue(chunks[i++]) : c.close(); },
  }), { headers: { "content-type": type } });
}

function fakes(overrides: Partial<Deps> = {}) {
  const settles: Array<{ id: string; charge: number; characters?: number }> = [];
  const reserves: Array<{ micros: number; kind: string }> = [];
  const spoken: string[] = [];
  const pending: Promise<unknown>[] = [];
  const deps: Deps = {
    userFromJwt: async (jwt) => (jwt === "good" ? "user-1" : null),
    reserve: async (_u, micros, kind) => { reserves.push({ micros, kind }); return { id: "v-1" }; },
    settle: async (id, charge, _meter, characters) => void settles.push({ id, charge, characters }),
    upstream: async () => { throw new Error("chat upstream must not be called"); },
    waitUntil: (p) => void pending.push(p),
    warm: () => { throw new Error("voice must not warm the chat provider"); },
    text: { model: "t", prices: { inputPerMtok: 1, outputPerMtok: 1 } },
    vision: { model: "v", prices: { inputPerMtok: 1, outputPerMtok: 1 } },
    maxTokensCap: 4096,
    voiceUpstream: async (text) => { spoken.push(text); return audio(); },
    voiceMicrosPerKchar: 150_000,
    searchUpstream: () => Promise.reject(new Error("search not used here")),
    searchPriceMicros: 5_000,
    ...overrides,
  };
  return { deps, settles, reserves, spoken, flush: () => Promise.all(pending) };
}

const voice = (body: unknown, jwt = "good") =>
  new Request("http://x/proxy/voice", {
    method: "POST",
    headers: { authorization: `Bearer ${jwt}` },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });

Deno.test("cost is ceil(chars × price / 1000) on code points", () => {
  assertEquals(voiceCostMicros(1, 150_000), 150);
  assertEquals(voiceCostMicros(3, 1), 1);
  assertEquals(voiceCostMicros(4000, 150_000), 600_000);
  assertEquals(codePoints("👋🏽é"), 3);
  assertThrows(() => voiceCostMicros(-1, 1), RangeError);
  assertThrows(() => voiceCostMicros(1, 0), RangeError);
});

Deno.test("voice requires a signed-in user before anything else", async () => {
  const { deps, reserves } = fakes();
  assertEquals((await handle(voice({ text: "hi" }, "bad"), deps)).status, 401);
  assertEquals(reserves.length, 0);
});

Deno.test("only {text} is accepted", async () => {
  for (const body of [{ text: "hi", voice_id: "x" }, { text: "hi", model_id: "y" }, { text: 1 }, {}, "[]", "{"]) {
    const { deps, reserves } = fakes();
    assertEquals((await handle(voice(body), deps)).status, 400, JSON.stringify(body));
    assertEquals(reserves.length, 0);
  }
});

Deno.test("empty or over-limit text is refused before reserving", async () => {
  for (const text of ["", "😀".repeat(MAX_VOICE_CHARS + 1)]) {
    const { deps, reserves } = fakes();
    assertEquals((await handle(voice({ text }), deps)).status, 400);
    assertEquals(reserves.length, 0);
  }
  const { deps, reserves } = fakes();
  await (await handle(voice({ text: "😀".repeat(MAX_VOICE_CHARS) }), deps)).arrayBuffer();
  assertEquals(reserves.length, 1);
});

Deno.test("reserves the exact cost tagged voice and sends the text upstream", async () => {
  const { deps, reserves, spoken } = fakes();
  await (await handle(voice({ text: "héllo 👋🏽" }), deps)).arrayBuffer();
  assertEquals(reserves, [{ micros: voiceCostMicros(codePoints("héllo 👋🏽"), 150_000), kind: "voice" }]);
  assertEquals(spoken, ["héllo 👋🏽"]);
});

Deno.test("audio streams through byte-for-byte and settles once at full cost with characters", async () => {
  const { deps, settles, flush } = fakes();
  const res = await handle(voice({ text: "hello" }), deps);
  assertEquals(res.status, 200);
  assertEquals(res.headers.get("content-type"), "application/octet-stream");
  assertEquals(new Uint8Array(await res.arrayBuffer()), PCM);
  await flush();
  assertEquals(settles, [{ id: "v-1", charge: voiceCostMicros(5, 150_000), characters: 5 }]);
});

Deno.test("upstream failures refund to zero with a curated error", async () => {
  const failures: Array<() => Promise<Response>> = [
    async () => { throw new Error("private"); },
    async () => new Response("private", { status: 401 }),
    async () => audio([new TextEncoder().encode('{"detail":"private"}')], "application/json"),
    async () => audio([new TextEncoder().encode("<html>")], "text/html"),
  ];
  for (const voiceUpstream of failures) {
    const { deps, settles, flush } = fakes({ voiceUpstream });
    const res = await handle(voice({ text: "hello" }), deps);
    assertEquals(res.status, 502);
    assert(!(await res.text()).includes("private"));
    await flush();
    assertEquals(settles.map((s) => s.charge), [0]);
  }
});

Deno.test("an upstream that ends before any byte refunds to zero", async () => {
  const { deps, settles, flush } = fakes({ voiceUpstream: async () => audio([]) });
  await (await handle(voice({ text: "hello" }), deps)).arrayBuffer();
  await flush();
  assertEquals(settles.map((s) => s.charge), [0]);
});

Deno.test("client cancel after the first byte settles once at full cost", async () => {
  const { deps, settles, flush } = fakes();
  const res = await handle(voice({ text: "hello" }), deps);
  const reader = res.body!.getReader();
  await reader.read();
  await reader.cancel();
  await flush();
  assertEquals(settles.map((s) => s.charge), [voiceCostMicros(5, 150_000)]);
});

Deno.test("reserve errors map to the same responses as chat", async () => {
  for (const [error, status] of [["insufficient_credits", 402], ["rate_limited", 429], ["too_many_open", 429], ["not_activated", 403]] as const) {
    const { deps, spoken } = fakes({ reserve: async () => ({ error }) });
    assertEquals((await handle(voice({ text: "hello" }), deps)).status, status);
    assertEquals(spoken.length, 0);
  }
});

Deno.test("settles at full cost on the first byte, before the stream ends", async () => {
  // A worker killed mid-stream (wall-clock limit) must not leave an open hold.
  const { deps, settles, flush } = fakes({
    voiceUpstream: async () => new Response(new ReadableStream<Uint8Array>({
      start(c) { c.enqueue(PCM); }, // never closes
    }), { headers: { "content-type": "audio/pcm" } }),
  });
  const res = await handle(voice({ text: "hello" }), deps);
  const reader = res.body!.getReader();
  await reader.read();
  await flush();
  assertEquals(settles.map((s) => s.charge), [voiceCostMicros(5, 150_000)]);
  await reader.cancel();
  await flush();
  assertEquals(settles.length, 1);
});
