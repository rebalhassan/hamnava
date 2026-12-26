import { assert, assertEquals } from "@std/assert";
import { type Deps, handle } from "./handler.ts";
import { EMPTY_METER, type Meter, reserveMicros } from "./metering.ts";

const SSE = [
  'event: message_start\ndata: {"type":"message_start","message":{"id":"m","usage":{"input_tokens":100,"output_tokens":1,"service_tier":"standard","cache_creation":{"ephemeral_5m_input_tokens":0}}}}\n\n',
  'event: content_block_delta\ndata: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}\n\n',
  'event: message_delta\ndata: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":20}}\n\n',
  'event: message_stop\ndata: {"type":"message_stop"}\n\n',
].join("");

function sseBody(chunkSize: number): ReadableStream<Uint8Array> {
  const bytes = new TextEncoder().encode(SSE);
  let offset = 0;
  return new ReadableStream({
    pull(c) {
      if (offset >= bytes.length) return c.close();
      c.enqueue(bytes.slice(offset, offset + chunkSize));
      offset += chunkSize;
    },
  });
}

function fakes(overrides: Partial<Deps> = {}) {
  const settles: Array<{ id: string; charge: number; meter: Meter }> = [];
  const sent: string[] = [];
  const pending: Promise<unknown>[] = [];
  const deps: Deps = {
    userFromJwt: async (jwt) => (jwt === "good" ? "user-1" : null),
    reserve: async () => ({ id: "res-1" }),
    settle: async (id, charge, meter) => void settles.push({ id, charge, meter }),
    upstream: async (body) => {
      sent.push(body);
      return new Response(sseBody(7), { headers: { "content-type": "text/event-stream" } });
    },
    waitUntil: (p) => void pending.push(p),
    warm: () => {},
    text: { model: "text-model", prices: { inputPerMtok: 1_000_000, outputPerMtok: 5_000_000 } },
    vision: { model: "vision-model", prices: { inputPerMtok: 3_000_000, outputPerMtok: 15_000_000 } },
    maxTokensCap: 4096,
    voiceUpstream: async () => { throw new Error("voice upstream must not be called"); },
    voiceMicrosPerKchar: 150_000,
    searchUpstream: () => Promise.reject(new Error("search not used here")),
    searchPriceMicros: 5_000,
    ...overrides,
  };
  return { deps, settles, sent, flush: () => Promise.all(pending) };
}

const request = (body: unknown, jwt = "good") =>
  new Request("http://x/proxy", { method: "POST", headers: { authorization: `Bearer ${jwt}` }, body: JSON.stringify(body) });

const chat = { model: "anything", max_tokens: 100000, stream: false, messages: [{ role: "user", content: "hi" }], thinking: { type: "adaptive" }, output_config: { effort: "max" } };

Deno.test("rejects a missing or bad token without reserving", async () => {
  let reserved = false;
  const { deps } = fakes({ reserve: async () => { reserved = true; return { id: "x" }; } });
  const res = await handle(request(chat, "bad"), deps);
  assertEquals(res.status, 401);
  assertEquals(reserved, false);
});

Deno.test("forces the server model, clamps max_tokens and drops other fields", async () => {
  const { deps, sent } = fakes();
  await (await handle(request(chat), deps)).text();
  const body = JSON.parse(sent[0]);
  assertEquals(body.model, "text-model");
  assertEquals(body.max_tokens, 4096);
  assertEquals(body.stream, true);
  assertEquals(body.thinking, undefined);
  assertEquals(body.output_config, undefined);
});

Deno.test("out of credits returns 402 and never calls the provider", async () => {
  const { deps, sent } = fakes({ reserve: async () => ({ error: "insufficient_credits" as const }) });
  const res = await handle(request(chat), deps);
  assertEquals(res.status, 402);
  assertEquals((await res.json()).error.type, "credits_exhausted");
  assertEquals(sent.length, 0);
});

Deno.test("a full stream passes through byte-for-byte and settles once at actual cost", async () => {
  const { deps, settles, flush } = fakes();
  const res = await handle(request(chat), deps);
  assertEquals(await res.text(), SSE);
  await flush();
  assertEquals(settles.length, 1);
  assertEquals(settles[0].meter, { ...EMPTY_METER, input: 100, output: 20, outputBytes: 2, complete: true });
  assertEquals(settles[0].charge, 200); // 100 * 1 + 20 * 5
});

/** An upstream that sends `events`, then stays open (or fails with `failure`). */
function unfinished(events: string, failure?: Error): Response {
  let sent = false;
  return new Response(new ReadableStream<Uint8Array>({
    pull(c) {
      if (!sent) { sent = true; if (events) c.enqueue(new TextEncoder().encode(events)); }
      else if (failure) c.error(failure);
      else return new Promise(() => {});
    },
  }));
}

const START = 'data: {"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1}}}\n\n';
const TEN_BYTES = 'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"0123456789"}}\n\n';

async function cancelAfter(events: string, body: unknown) {
  let reserved = 0;
  const sent: string[] = [];
  const { deps, settles, flush } = fakes({
    reserve: async (_u, micros) => { reserved = micros; return { id: "res-1" }; },
    upstream: async (b) => { sent.push(b); return unfinished(events); },
  });
  const reader = (await handle(request(body), deps)).body!.getReader();
  if (events) await reader.read();
  await reader.cancel();
  await flush();
  assertEquals(settles.length, 1);
  return { charge: settles[0].charge, reserved, bytes: new TextEncoder().encode(sent[0]).length, deps };
}

Deno.test("client cancel settles once at the reported input plus the streamed bytes", async () => {
  const { charge } = await cancelAfter(START + TEN_BYTES + TEN_BYTES, chat);
  assertEquals(charge, 200); // 100 * 1 + 20 * 5
});

Deno.test("client cancel before any usage is charged the input estimate", async () => {
  const text = await cancelAfter("", chat);
  assertEquals(text.charge, reserveMicros(text.bytes, 0, text.deps.text.prices));
  assert(text.charge > 0 && text.charge < text.reserved);
  const vision = await cancelAfter("", screenshot);
  assertEquals(vision.charge, reserveMicros(vision.bytes, 0, vision.deps.vision.prices, 1));
});

Deno.test("client cancel never charges more than was reserved", async () => {
  for (const tokens of [1_000_000_000, Number.MAX_SAFE_INTEGER]) {
    const { charge, reserved } = await cancelAfter(
      `data: {"type":"message_start","message":{"usage":{"input_tokens":${tokens}}}}\n\n`, screenshot);
    assertEquals(charge, reserved);
  }
});

Deno.test("a stream that fails midway keeps the whole reservation", async () => {
  let reserved = 0;
  const { deps, settles, flush } = fakes({
    reserve: async (_u, micros) => { reserved = micros; return { id: "res-1" }; },
    upstream: async () => unfinished(START + TEN_BYTES, new Error("reset")),
  });
  const res = await handle(request(chat), deps);
  await res.text().catch(() => {});
  await flush();
  assertEquals(settles.map((s) => s.charge), [reserved]);
});
Deno.test("an upstream error refunds everything and passes the error through", async () => {
  const { deps, settles, flush } = fakes({
    upstream: async () => new Response('{"type":"error","error":{"type":"overloaded_error","message":"busy"}}', { status: 529 }),
  });
  const res = await handle(request(chat), deps);
  assertEquals(res.status, 529);
  await flush();
  assertEquals(settles.map((s) => s.charge), [0]);
});

Deno.test("oversized bodies are refused before reserving", async () => {
  const { deps, sent } = fakes();
  const res = await handle(request({ messages: [{ role: "user", content: "x".repeat(4 * 1024 * 1024 + 1) }] }), deps);
  assertEquals(res.status, 413);
  assert(sent.length === 0);
});
Deno.test("method, invalid JSON and malformed messages fail without a reservation", async () => {
  let count = 0;
  const { deps } = fakes({ reserve: async () => { count++; return { id: "x" }; } });
  assertEquals((await handle(new Request("http://x"), deps)).status, 405);
  for (const body of ["{", "null", "[]", '{"messages":1}']) {
    assertEquals((await handle(new Request("http://x", { method: "POST", headers: { authorization: "Bearer good" }, body }), deps)).status, 400);
  }
  assertEquals(count, 0);
});

Deno.test("streamed oversized input is bounded before fully buffering", async () => {
  let pulls = 0;
  const body = new ReadableStream<Uint8Array>({
    pull(c) { pulls++; c.enqueue(new Uint8Array(1024 * 1024)); },
  });
  const { deps } = fakes();
  const res = await handle(new Request("http://x", { method: "POST", headers: { authorization: "Bearer good" }, body }), deps);
  assertEquals(res.status, 413);
  assert(pulls <= 7);
});

Deno.test("upstream connection failure refunds the reservation", async () => {
  const { deps, settles, flush } = fakes({ upstream: async () => { throw new Error("private"); } });
  const res = await handle(request(chat), deps);
  assertEquals(res.status, 502);
  assert(!(await res.text()).includes("private"));
  await flush();
  assertEquals(settles.map((s) => s.charge), [0]);
});

Deno.test("database and auth failures become curated errors", async () => {
  for (const override of [
    { userFromJwt: async () => { throw new Error("private"); } },
    { reserve: async () => { throw new Error("private"); } },
  ]) {
    const { deps } = fakes(override);
    const res = await handle(request(chat), deps);
    assertEquals(res.status, 502);
    assert(!(await res.text()).includes("private"));
  }
});

Deno.test("unmetered document, URL image and multiple-image features are refused", async () => {
  const image = { type: "image", source: { type: "base64", media_type: "image/png", data: "AA==" } };
  for (const extra of [
    { messages: [{ role: "user", content: [{ type: "document", source: { type: "base64", media_type: "application/pdf", data: "AA==" } }] }] },
    { messages: [{ role: "user", content: [{ type: "image", source: { type: "url", url: "https://example.com/a.png" } }] }] },
    { messages: [{ role: "user", content: [image, image] }] },
  ]) {
    let reserved = false;
    const { deps } = fakes({ reserve: async () => { reserved = true; return { id: "r" }; } });
    assertEquals((await handle(request({ ...chat, ...extra }), deps)).status, 400);
    assertEquals(reserved, false);
  }
});

const ephemeral = { type: "ephemeral" };
const inlineImage = { type: "image", source: { type: "base64", media_type: "image/png", data: "AA==" } };

Deno.test("cache markers on a system block and the image reach the provider unchanged", async () => {
  const { deps, sent } = fakes();
  const system = [{ type: "text", text: "you are hamnava", cache_control: ephemeral }];
  const messages = [{ role: "user", content: [{ ...inlineImage, cache_control: ephemeral }, { type: "text", text: "hi" }] }];
  const res = await handle(request({ system, messages }), deps);
  assertEquals(res.status, 200);
  await res.text();
  assertEquals(JSON.parse(sent[0]).system, system);
  assertEquals(JSON.parse(sent[0]).messages, messages);
});

Deno.test("cache markers anywhere else, of any other shape, or in excess are refused before reserving", async () => {
  const marked = (cache_control: unknown) => ({ system: [{ type: "text", text: "s", cache_control }] });
  const text = { type: "text", text: "hi" };
  for (const extra of [
    marked({ type: "ephemeral", ttl: "1h" }),
    marked({ type: "ephemeral", ttl: "5m" }),
    marked({ type: "persistent" }),
    marked({}),
    marked(["ephemeral"]),
    marked("ephemeral"),
    marked(null),
    { cache_control: ephemeral },
    { tools: [{ name: "t", input_schema: { type: "object" }, cache_control: ephemeral }] },
    { messages: [{ role: "user", content: "hi", cache_control: ephemeral }] },
    { messages: [{ role: "user", content: [{ ...text, cache_control: ephemeral }] }] },
    { messages: [{ role: "user", content: [{ ...inlineImage, source: { ...inlineImage.source, cache_control: ephemeral } }] }] },
    { messages: [{ role: "user", content: [{ ...inlineImage, cache_control: { type: "ephemeral", ttl: "1h" } }] }] },
    { system: [1, 2, 3].map(() => ({ ...text, cache_control: ephemeral })) },
    { system: [1, 2].map(() => ({ ...text, cache_control: ephemeral })), messages: [{ role: "user", content: [{ ...inlineImage, cache_control: ephemeral }] }] },
  ]) {
    let reserved = false;
    const { deps, sent } = fakes({ reserve: async () => { reserved = true; return { id: "r" }; } });
    const res = await handle(request({ ...chat, ...extra }), deps);
    assertEquals(res.status, 400, JSON.stringify(extra));
    assertEquals((await res.json()).error.type, "invalid_request_error");
    assertEquals(reserved, false);
    assertEquals(sent.length, 0);
  }
});

Deno.test("a tool parameter that happens to be named cache_control is not a marker", async () => {
  const { deps, sent } = fakes();
  const tools = [{ name: "t", input_schema: { type: "object", properties: { cache_control: { type: "string" } } } }];
  await (await handle(request({ ...chat, tools }), deps)).text();
  assertEquals(JSON.parse(sent[0]).tools, tools);
});

Deno.test("a request without markers forwards exactly the same bytes as before", async () => {
  const { deps, sent } = fakes();
  await (await handle(request({
    tools: [{ name: "t", description: "d", input_schema: { type: "object" } }],
    messages: [{ role: "user", content: [{ type: "text", text: "h\u00e9 \"q\"" }, inlineImage] }],
    system: [{ type: "text", text: "s" }],
    max_tokens: 9, thinking: { type: "disabled" },
  }), deps)).text();
  assertEquals(sent[0], '{"model":"vision-model","max_tokens":9,"stream":true,"system":[{"type":"text","text":"s"}],' +
    '"messages":[{"role":"user","content":[{"type":"text","text":"h\u00e9 \\"q\\""},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]}],' +
    '"tools":[{"name":"t","description":"d","input_schema":{"type":"object"}}]}');
});
Deno.test("message_stop without complete usage keeps the whole reservation", async () => {
  for (const prefix of ["", 'data: {"type":"message_start","message":{"usage":{"input_tokens":100}}}\n\n']) {
    let reserved = 0;
    const { deps, settles, flush } = fakes({
      reserve: async (_user, amount) => { reserved = amount; return { id: "r" }; },
      upstream: async () => new Response(prefix + 'data: {"type":"message_stop"}\n\n'),
    });
    await (await handle(request(chat), deps)).text();
    await flush();
    assertEquals(settles.map((s) => s.charge), [reserved]);
  }
});

Deno.test("a compressed screenshot receives an explicit image token allowance", async () => {
  let reserved = 0;
  const { deps, flush } = fakes({ reserve: async (_user, micros) => { reserved = micros; return { id: "r" }; } });
  const res = await handle(request({ ...chat, max_tokens: 1, messages: [{ role: "user", content: [{
    type: "image", source: { type: "base64", media_type: "image/png", data: "AA==" },
  }] }] }), deps);
  await res.text();
  await flush();
  assert(reserved >= 4_000);
});

const screenshot = { ...chat, max_tokens: 10, messages: [{ role: "user", content: [
  { type: "text", text: "what is this?" },
  { type: "image", source: { type: "base64", media_type: "image/png", data: "AA==" } },
] }] };

Deno.test("a screenshot request uses the vision model and vision prices", async () => {
  let reserved = 0;
  const { deps, sent, flush } = fakes({ reserve: async (_u, micros) => { reserved = micros; return { id: "r" }; } });
  await (await handle(request(screenshot), deps)).text();
  await flush();
  assertEquals(JSON.parse(sent[0]).model, "vision-model");
  assertEquals(reserved, reserveMicros(new TextEncoder().encode(sent[0]).length, 10, deps.vision.prices, 1));
});

Deno.test("text-only requests use the text model", async () => {
  const { deps, sent } = fakes();
  await (await handle(request(chat), deps)).text();
  assertEquals(JSON.parse(sent[0]).model, "text-model");
});

Deno.test("a vision reply settles at vision prices", async () => {
  const { deps, settles, flush } = fakes();
  await (await handle(request(screenshot), deps)).text();
  await flush();
  assertEquals(settles[0].charge, 600); // 100 * 3 + 20 * 15
});

Deno.test("chat reservations are tagged chat", async () => {
  const kinds: string[] = [];
  const { deps } = fakes({ reserve: async (_u, _m, kind) => { kinds.push(kind); return { id: "r" }; } });
  await (await handle(request(chat), deps)).text();
  assertEquals(kinds, ["chat"]);
});

Deno.test("not_activated maps to credits_not_enabled", async () => {
  const { deps } = fakes({ reserve: async () => ({ error: "not_activated" as const }) });
  const res = await handle(request(chat), deps);
  assertEquals(res.status, 403);
  assertEquals((await res.json()).error.type, "credits_not_enabled");
});

Deno.test("paid server tools are rejected before reserving", async () => {
  let reserved = false;
  const { deps } = fakes({ reserve: async () => { reserved = true; return { id: "x" }; } });
  const res = await handle(request({ ...chat, tools: [{ type: "web_search_20250305", name: "web_search" }] }), deps);
  assertEquals(res.status, 400);
  assertEquals(reserved, false);
});

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A POST whose body stays open until the test finishes it, with every dependency call logged in order. */
function held(declared: string | null, overrides: Partial<Deps> = {}, jwt = "good") {
  const log: string[] = [];
  const reserves: number[] = [];
  let controller!: ReadableStreamDefaultController<Uint8Array>;
  const body = new ReadableStream<Uint8Array>({
    start(c) { controller = c; },
    cancel() { log.push("body cancelled"); },
  });
  const base = fakes(overrides);
  const deps: Deps = {
    ...base.deps,
    userFromJwt: (token) => { log.push("auth"); return base.deps.userFromJwt(token); },
    reserve: (user, micros, kind) => { log.push("reserve"); reserves.push(micros); return base.deps.reserve(user, micros, kind); },
    upstream: (sent) => { log.push("upstream"); return base.deps.upstream(sent); },
    warm: () => { log.push("warm"); base.deps.warm(); },
  };
  const headers: Record<string, string> = { authorization: `Bearer ${jwt}` };
  if (declared !== null) headers["x-hamnava-reserve-bytes"] = declared;
  const response = handle(new Request("http://x/proxy", { method: "POST", headers, body }), deps);
  return {
    ...base, log, reserves, response,
    send: (text: string) => { log.push("chunk"); controller.enqueue(new TextEncoder().encode(text)); },
    end: () => controller.close(),
    fail: () => controller.error(new Error("client went away")),
  };
}

const chatJson = JSON.stringify(chat);
const [chatHead, chatTail] = [chatJson.slice(0, 40), chatJson.slice(40)];
const DECLARED = 10_000;

Deno.test("auth starts before the body is finished, and a plain POST still reserves after it", async () => {
  const h = held(null);
  h.send(chatHead);
  await tick();
  assertEquals(h.log, ["auth", "chunk"]);
  h.send(chatTail);
  h.end();
  assertEquals(await (await h.response).text(), SSE);
  assertEquals(h.log, ["auth", "chunk", "chunk", "reserve", "upstream"]);
});

Deno.test("a declared size reserves and warms the provider while the body is still arriving", async () => {
  const h = held(String(DECLARED));
  h.send(chatHead);
  await tick();
  assertEquals(h.log.toSorted(), ["auth", "chunk", "reserve", "warm"]);
  assertEquals(h.reserves, [reserveMicros(DECLARED, 4096, h.deps.vision.prices, 1)]);
  h.send(chatTail);
  h.end();
  assertEquals(await (await h.response).text(), SSE);
  await h.flush();
  assertEquals(h.reserves.length, 1);
  assertEquals(h.settles.map((s) => [s.id, s.charge]), [["res-1", 200]]);
});

Deno.test("the early reservation uses whichever model costs more", async () => {
  const dear = { model: "dear-text", prices: { inputPerMtok: 9_000_000, outputPerMtok: 45_000_000 } };
  const h = held(String(DECLARED), { text: dear });
  h.send(chatJson);
  h.end();
  await (await h.response).text();
  assertEquals(h.reserves, [reserveMicros(DECLARED, 4096, dear.prices, 1)]);
});

Deno.test("an early-reserved reply never settles above what the finished request would reserve", async () => {
  const h = held(String(DECLARED), { upstream: async () => unfinished(START, new Error("reset")) });
  h.send(JSON.stringify({ ...chat, max_tokens: 5 }));
  h.end();
  await (await h.response).text().catch(() => {});
  await h.flush();
  const forwarded = JSON.stringify({ model: "text-model", max_tokens: 5, stream: true, messages: chat.messages });
  assertEquals(h.settles.map((s) => s.charge), [reserveMicros(forwarded.length, 5, h.deps.text.prices)]);
});

Deno.test("an early reservation that ends without a provider stream is refunded once", async () => {
  const cases: Array<[string, number, Partial<Deps>, (h: ReturnType<typeof held>) => void]> = [
    ["body longer than declared", 413, {}, (h) => h.send("x".repeat(DECLARED + 1))],
    ["invalid JSON", 400, {}, (h) => { h.send("{"); h.end(); }],
    ["invalid shape", 400, {}, (h) => { h.send('{"messages":1}'); h.end(); }],
    ["client went away", 502, {}, (h) => h.fail()],
    ["provider unreachable", 502, { upstream: async () => { throw new Error("private"); } }, (h) => { h.send(chatJson); h.end(); }],
    ["provider refused", 529, { upstream: async () => new Response("{}", { status: 529 }) }, (h) => { h.send(chatJson); h.end(); }],
  ];
  for (const [name, status, overrides, finish] of cases) {
    const h = held(String(DECLARED), overrides);
    await tick();
    assertEquals(h.reserves.length, 1, name);
    finish(h);
    assertEquals((await h.response).status, status, name);
    await h.flush();
    assertEquals(h.settles.map((s) => [s.id, s.charge]), [["res-1", 0]], name);
  }
});

Deno.test("a body that fits its declaration but forwards larger is refused and refunded", async () => {
  // 1e20 is 4 bytes on the wire and 21 once re-serialized.
  const numbers = `[${Array(2000).fill("1e20").join(",")}]`;
  const body = `{"messages":[{"role":"user","content":"hi"}],"tools":[{"name":"t","input_schema":{"enum":${numbers}}}]}`;
  const oneModel = fakes().deps.vision; // A dearer vision hold would cover the growth.
  const h = held(String(body.length), { text: oneModel });
  h.send(body);
  h.end();
  assertEquals((await h.response).status, 413);
  await h.flush();
  assertEquals(h.settles.map((s) => s.charge), [0]);
  assert(!h.log.includes("upstream"));
});

Deno.test("a body of exactly the declared size is accepted", async () => {
  const h = held(String(chatJson.length));
  h.send(chatJson);
  h.end();
  assertEquals((await h.response).status, 200);
});

Deno.test("auth and reserve failures answer without waiting for the body", async () => {
  for (const declared of [String(DECLARED), null]) {
    const h = held(declared, {}, "bad");
    h.send(chatHead);
    assertEquals((await h.response).status, 401);
    assertEquals(h.log.toSorted(), ["auth", "body cancelled", "chunk"]);
  }
  for (const [overrides, status] of [
    [{ reserve: async () => ({ error: "insufficient_credits" as const }) }, 402],
    [{ reserve: async () => { throw new Error("private"); } }, 502],
    [{ userFromJwt: async () => { throw new Error("private"); } }, 502],
  ] as const) {
    const h = held(String(DECLARED), overrides);
    h.send(chatHead);
    assertEquals((await h.response).status, status);
    assert(h.log.includes("body cancelled"));
    await h.flush();
    assertEquals(h.settles, []);
  }
});

Deno.test("an unusable size header falls back to reserving after the body", async () => {
  for (const declared of ["", "0", "-5", "1.5", "1e3", "abc", "10, 10", String(4 * 1024 * 1024 + 1), "9".repeat(400)]) {
    const h = held(declared);
    h.send(chatHead);
    await tick();
    assertEquals(h.log, ["auth", "chunk"], declared);
    h.send(chatTail);
    h.end();
    await (await h.response).text();
    assertEquals(h.log, ["auth", "chunk", "chunk", "reserve", "upstream"], declared);
  }
});

Deno.test("a plain POST keeps its upstream body and reservation", async () => {
  const h = held(null);
  h.send(chatJson);
  h.end();
  await (await h.response).text();
  const forwarded = '{"model":"text-model","max_tokens":4096,"stream":true,"messages":[{"role":"user","content":"hi"}]}';
  assertEquals(h.sent, [forwarded]);
  assertEquals(h.reserves, [reserveMicros(forwarded.length, 4096, h.deps.text.prices)]);
});