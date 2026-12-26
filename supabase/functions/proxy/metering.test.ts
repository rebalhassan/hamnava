import { assert, assertEquals, assertThrows } from "@std/assert";
import { cancelledMicros, costMicros, EMPTY_METER, foldEvent, reserveMicros } from "./metering.ts";

const prices = { inputPerMtok: 1_000_000, outputPerMtok: 5_000_000 };

Deno.test("usage comes from message_start and message_delta", () => {
  let m = foldEvent(EMPTY_METER, '{"type":"message_start","message":{"usage":{"input_tokens":100,"cache_read_input_tokens":20,"output_tokens":1,"service_tier":"standard","cache_creation":{"ephemeral_5m_input_tokens":0},"server_tool_use":{"web_search_requests":0}}}}');
  m = foldEvent(m, '{"type":"content_block_delta","delta":{"text":"hi"}}');
  m = foldEvent(m, '{"type":"message_delta","usage":{"output_tokens":42}}');
  assertEquals(m, { ...EMPTY_METER, input: 120, cacheRead: 20, output: 42, outputBytes: 2 });
  assertEquals(foldEvent(m, '{"type": "message_stop"}').complete, true);
});

Deno.test("garbage data lines leave the meter unchanged", () => {
  assertEquals(foldEvent(EMPTY_METER, "not json"), EMPTY_METER);
  assertEquals(foldEvent(EMPTY_METER, "[DONE]"), EMPTY_METER);
  assertEquals(foldEvent(EMPTY_METER, "null"), EMPTY_METER);
  assertEquals(foldEvent(EMPTY_METER, '{"type":"message_start","message":{"usage":{"input_tokens":-1}}}'), EMPTY_METER);
});

Deno.test("invalid prices and unsafe amounts fail closed", () => {
  assertThrows(() => reserveMicros(1, 1, { inputPerMtok: NaN, outputPerMtok: 1 }));
  assertThrows(() => reserveMicros(1, 1, { inputPerMtok: -1, outputPerMtok: 1 }));
  assertThrows(() => reserveMicros(Number.MAX_SAFE_INTEGER, 1, prices));
});

Deno.test("cost rounds up to whole micros", () => {
  assertEquals(costMicros({ ...EMPTY_METER, input: 1 }, { inputPerMtok: 3, outputPerMtok: 5 }), 1);
  assertEquals(costMicros({ ...EMPTY_METER, input: 1 }, prices), 1);
  assertEquals(costMicros({ ...EMPTY_METER, input: 1_000_000, output: 1_000_000 }, prices), 6_000_000);
});

Deno.test("compressed images reserve tokens beyond their encoded byte length", () => {
  assertEquals(reserveMicros(100, 1, prices, 1), 5130); // 4100 * 1.25 + 5
});

Deno.test("reservation bounds any cost the request can produce", () => {
  for (let i = 0; i < 1000; i++) {
    const bodyBytes = Math.floor(Math.random() * 4_000_000);
    const maxTokens = 1 + Math.floor(Math.random() * 4096);
    // A token is never shorter than one byte, so input tokens <= body bytes (+ overhead),
    // and a cache write is the dearest way to bill one.
    const input = bodyBytes + 2_000;
    const cacheWrite = Math.floor(Math.random() * (input + 1));
    const cacheRead = Math.floor(Math.random() * (input - cacheWrite + 1));
    const worst = { ...EMPTY_METER, input, cacheWrite, cacheRead, output: maxTokens };
    assert(reserveMicros(bodyBytes, maxTokens, prices) >= costMicros(worst, prices));
  }
});

Deno.test("cache writes cost 5/4 and cache reads 1/10 of plain input", () => {
  const cheap = { inputPerMtok: 1000, outputPerMtok: 5000 };
  const million = { input: 1_000_000, output: 0, outputBytes: 0, complete: true };
  assertEquals(costMicros({ ...million, cacheWrite: 1_000_000, cacheRead: 0 }, cheap), 1250);
  assertEquals(costMicros({ ...million, cacheWrite: 0, cacheRead: 1_000_000 }, cheap), 100);
  assertEquals(costMicros({ ...EMPTY_METER, input: 3, cacheWrite: 1, cacheRead: 1 }, prices), 3); // 2.35
});

Deno.test("cached tokens are a subset of the input", () => {
  assertThrows(() => costMicros({ ...EMPTY_METER, input: 3, cacheWrite: 2, cacheRead: 2 }, prices), RangeError);
});

Deno.test("message_start splits cached input out of the total", () => {
  const m = foldEvent(EMPTY_METER, '{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_creation_input_tokens":200,"cache_read_input_tokens":3000}}}');
  assertEquals(m, { ...EMPTY_METER, input: 3210, cacheWrite: 200, cacheRead: 3000 });
});

Deno.test("a reservation assumes the whole input is a cache write", () => {
  assertEquals(reserveMicros(1000, 0, prices), costMicros({ ...EMPTY_METER, input: 3000, cacheWrite: 3000 }, prices));
});
Deno.test("reply content is counted in UTF-8 bytes across every delta kind", () => {
  let m = foldEvent(EMPTY_METER, '{"type":"content_block_delta","delta":{"type":"text_delta","text":"h\u00e9"}}');
  m = foldEvent(m, '{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"abc"}}');
  m = foldEvent(m, '{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{}"}}');
  assertEquals(m, { ...EMPTY_METER, outputBytes: 8 });
  for (const delta of ['null', '{}', '{"text":5}', '"x"']) {
    assertEquals(foldEvent(m, `{"type":"content_block_delta","delta":${delta}}`), m);
  }
});

Deno.test("a cancelled reply is charged for its input and the output streamed so far", () => {
  const meter = { ...EMPTY_METER, input: 100, output: 1, outputBytes: 20 };
  assertEquals(cancelledMicros(meter, true, 10_000, 7, 4096, prices), 200); // 100 + 20 * 5
  assertEquals(cancelledMicros({ ...meter, output: 30 }, true, 10_000, 7, 4096, prices), 250);
  assertEquals(cancelledMicros(meter, true, 10_000, 7, 10, prices), 150); // never more than max_tokens
  assertEquals(cancelledMicros(meter, true, 120, 7, 4096, prices), 120); // never more than reserved
  assertEquals(cancelledMicros(EMPTY_METER, false, 10_000, 7, 4096, prices), 7);
  assertEquals(cancelledMicros(EMPTY_METER, false, 5, 7, 4096, prices), 5);
});