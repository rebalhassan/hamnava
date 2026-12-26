import { assert, assertEquals } from "@std/assert";
import { type Deps, handle, RESERVE_ERRORS } from "./handler.ts";
import { MAX_HITS, MAX_SEARCH_QUERY, MAX_SNIPPET } from "./search.ts";

const PRICE = 12_345;

const tavily = (results: unknown[]): Response =>
  new Response(JSON.stringify({ query: "q", results, response_time: 0.2 }), {
    headers: { "content-type": "application/json" },
  });

function fakes(overrides: Partial<Deps> = {}) {
  const settles: Array<{ id: string; charge: number }> = [];
  const reserves: Array<{ micros: number; kind: string }> = [];
  const searched: string[] = [];
  const pending: Promise<unknown>[] = [];
  const deps: Deps = {
    userFromJwt: async (jwt) => (jwt === "good" ? "user-1" : null),
    reserve: async (_u, micros, kind) => { reserves.push({ micros, kind }); return { id: "s-1" }; },
    settle: async (id, charge) => void settles.push({ id, charge }),
    upstream: async () => { throw new Error("chat upstream must not be called"); },
    waitUntil: (p) => void pending.push(p),
    warm: () => { throw new Error("search must not warm the chat provider"); },
    text: { model: "t", prices: { inputPerMtok: 1, outputPerMtok: 1 } },
    vision: { model: "v", prices: { inputPerMtok: 1, outputPerMtok: 1 } },
    maxTokensCap: 4096,
    voiceUpstream: async () => { throw new Error("voice upstream must not be called"); },
    voiceMicrosPerKchar: 150_000,
    searchUpstream: async (query) => {
      searched.push(query);
      return tavily([{ title: "T", url: "https://a.example/", content: "snippet", score: 0.9 }]);
    },
    searchPriceMicros: PRICE,
    ...overrides,
  };
  return { deps, settles, reserves, searched, flush: () => Promise.all(pending) };
}

const search = (body: unknown, jwt = "good", path = "/functions/v1/proxy/search") =>
  new Request(`http://x${path}`, {
    method: "POST",
    headers: { authorization: `Bearer ${jwt}` },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });

Deno.test("search requires a signed-in user before anything else", async () => {
  const { deps, reserves, searched } = fakes();
  assertEquals((await handle(search({ query: "hi" }, "bad"), deps)).status, 401);
  assertEquals((await handle(search({ query: "hi" }, ""), deps)).status, 401);
  assertEquals(reserves.length, 0);
  assertEquals(searched.length, 0);
});

Deno.test("the /functions/v1/proxy/search route reaches the search handler", async () => {
  const { deps, reserves, searched, flush } = fakes();
  const res = await handle(search({ query: "hello" }), deps);
  assertEquals(res.status, 200);
  await res.arrayBuffer();
  await flush();
  assertEquals(reserves, [{ micros: PRICE, kind: "search" }]);
  assertEquals(searched, ["hello"]);
});

Deno.test("only {query} with 1 to 300 code points is accepted", async () => {
  const bad: unknown[] = [
    { query: "hi", extra: 1 },
    { query: 1 },
    { query: "" },
    { q: "hi" },
    {},
    [],
    "[]",
    "{",
    "null",
    { query: "😀".repeat(MAX_SEARCH_QUERY + 1) },
  ];
  for (const body of bad) {
    const { deps, reserves, searched } = fakes();
    const res = await handle(search(body), deps);
    assertEquals(res.status, 400, JSON.stringify(body));
    assertEquals((await res.json()).error.type, "invalid_request_error");
    assertEquals(reserves.length, 0);
    assertEquals(searched.length, 0);
  }
  const { deps, reserves, flush } = fakes();
  const res = await handle(search({ query: "😀".repeat(MAX_SEARCH_QUERY) }), deps);
  assertEquals(res.status, 200);
  await res.arrayBuffer();
  await flush();
  assertEquals(reserves.length, 1);
});

Deno.test("an oversized body is refused with 413 before reserving", async () => {
  const { deps, reserves } = fakes();
  const res = await handle(search({ query: "x".repeat(200_000) }), deps);
  assertEquals(res.status, 413);
  assertEquals(reserves.length, 0);
});

Deno.test("reserve errors map to the same responses as chat", async () => {
  for (const error of ["insufficient_credits", "rate_limited", "too_many_open", "not_activated"] as const) {
    const { deps, searched } = fakes({ reserve: async () => ({ error }) });
    const res = await handle(search({ query: "hello" }), deps);
    const expected = RESERVE_ERRORS[error]();
    assertEquals(res.status, expected.status);
    assertEquals(await res.json(), await expected.json());
    assertEquals(searched.length, 0);
  }
  const { deps } = fakes({ reserve: async () => ({ error: "insufficient_credits" }) });
  const res = await handle(search({ query: "hello" }), deps);
  assertEquals(res.status, 402);
  assertEquals((await res.json()).error.type, "credits_exhausted");
});

Deno.test("success settles exactly the price and returns mapped hits", async () => {
  const { deps, settles, flush } = fakes();
  const res = await handle(search({ query: "hello" }), deps);
  assertEquals(res.status, 200);
  assert(res.headers.get("content-type")?.includes("application/json"));
  assertEquals(await res.json(), { hits: [{ title: "T", url: "https://a.example/", snippet: "snippet" }] });
  await flush();
  assertEquals(settles, [{ id: "s-1", charge: PRICE }]);
});

Deno.test("hits are capped, snippets clipped by code point, bad urls dropped, extra keys removed", async () => {
  const long = "😀é".repeat(200); // 400 code points
  const results = [
    { title: "js", url: "javascript:alert(1)", content: "x", score: 1 },
    { title: "file", url: "file:///etc/passwd", content: "x", score: 1 },
    ...Array.from({ length: 12 }, (_, i) => ({
      title: `T${i}`,
      url: `https://e.example/${i}`,
      content: long,
      score: 0.5,
      raw_content: "secret",
    })),
  ];
  const { deps, flush } = fakes({ searchUpstream: async () => tavily(results) });
  const res = await handle(search({ query: "hello" }), deps);
  assertEquals(res.status, 200);
  const body = await res.json();
  assertEquals(Object.keys(body), ["hits"]);
  assertEquals(body.hits.length, MAX_HITS);
  for (const hit of body.hits) {
    assertEquals(Object.keys(hit).sort(), ["snippet", "title", "url"]);
    assertEquals([...hit.snippet].length, MAX_SNIPPET);
    assert(/^https?:\/\//.test(hit.url));
  }
  assertEquals(body.hits[0].title, "T0");
  await flush();
});

Deno.test("Tavily failures settle zero and answer 502 without leaking details", async () => {
  const failures: Array<() => Promise<Response>> = [
    async () => { throw new Error("private"); },
    async () => new Response("private", { status: 500 }),
    async () => new Response("private", { status: 401 }),
    async () => new Response("<html>private</html>", { status: 200, headers: { "content-type": "text/html" } }),
    async () => new Response("not json private", { status: 200 }),
    async () => new Response(JSON.stringify({ results: "private" }), { status: 200 }),
    async () => new Response(JSON.stringify({ nothing: "private" }), { status: 200 }),
  ];
  for (const searchUpstream of failures) {
    const { deps, settles, reserves, flush } = fakes({ searchUpstream });
    const res = await handle(search({ query: "hello" }), deps);
    assertEquals(res.status, 502);
    const text = await res.text();
    assert(!text.includes("private"), text);
    assert(text.includes("overloaded_error"), text);
    assert(text.includes("Search is temporarily unavailable."), text);
    await flush();
    assertEquals(reserves.length, 1);
    assertEquals(settles.map((s) => s.charge), [0]);
  }
});
