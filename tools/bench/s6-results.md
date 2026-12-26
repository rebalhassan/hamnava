# S6: held-open request body and cache pre-warm

Run: `cargo run -p bench --bin s6_held_body` with `ANTHROPIC_API_KEY` set.
Optional env: `SPIKE_MODEL` (default `claude-haiku-5-5`), `SPIKE_HOLDS`
(default `2,5,10,20,40` seconds), `SPIKE_REPS` (default `5`), `SPIKE_MODES`
(default `baseline,held,trickle,prewarm`), `SPIKE_TRICKLE_SECS` (default `3`).

Measured 2026-12-23 on Windows over HTTP/2, `claude-haiku-5-5`, thinking
off. Request: 663,051-byte first part (system prompt plus one JPEG), 40-byte
tail. All times are milliseconds from "transcript ready" to the first text
of the reply; headers, `message_start` and first text arrived together in
every run. Five runs each.

## Results

| run | min | median | max | outcome |
|---|---|---|---|---|
| baseline (one POST) | 980 | 1068 | 1522 | ok |
| held 2 s | 666 | 770 | 931 | ok |
| held 5 s | 732 | 812 | 912 | ok |
| held 10 s | 835 | 933 | 986 | ok |
| held 20 s | - | - | - | all 5 failed before the tail was sent |
| held 40 s | - | - | - | both attempts failed before the tail was sent |
| pre-warm, then one POST | 1023 | 1076 | 1673 | ok, 8,402 tokens read from cache every time |

Keyless probe (dummy key, 5 s hold): the 401 arrived while the body was
still open.

## Verdicts

- **A silent body is cut at 15.0 s of idle.** Second run (two attempts per
  row): a 14 s hold succeeded; 18 s and 30 s holds were ended at 15,004 to
  15,024 ms after opening, every time, with an HTTP/2 stream reset
  (`PROTOCOL_ERROR`) before the tail could be sent.
- **One space every 3 s keeps it alive.** With the trickle, holds of 14, 18
  and 30 s all succeeded (769 to 973 ms to first text). The limit is an
  idle timer, not a cap on total body time, so a hold can last as long as
  the utterance. 30 s is the longest tested.
- **Held body saves about 300 ms at a 2 s hold** (median 770 against 1068),
  about 255 ms at 5 s and about 135 ms at 10 s. The saving shrinking with
  hold length is not explained; five runs per row is too few to be sure it
  is real.
- **Pre-warm works but buys no time at this prompt size.** The cache read is
  confirmed (8,402 tokens), yet the median is 1076 against a baseline of
  1068. It is dropped as a latency measure. Ordinary caching stays for cost.
- **About 770 ms of the path is the provider's own time to first token plus
  one round trip**, on this model with thinking off. Nothing on the request
  side moves it. Only speculation (starting before key-release) hides it.

## Still open

- Holds longer than 30 s (a recording can run to 60 s), and whether the
  padding spaces are counted or billed in any way.
- The same numbers on the model the app actually ships, and through the
  credits proxy.
