# Moonshine dictation: Windows feasibility checkpoint

**Task 1 gate: not passed.** A direct native probe runs Moonshine Tiny Streaming on the target Windows CPU, but the initial feed/finalize configuration loses a common single-word response at release, and the existing English recognition fixture exposes a separate quality regression versus Whisper. No installer, desktop integration or 400 ms end-to-end claim follows from this probe.

## Release and native compatibility

- Target: Windows x64, Intel Core i7-12800H (14 cores, 20 logical processors), MSVC 14.52; optimized standalone C++ probe, no GPU. This is decoder measurement, not an interactive microphone or desktop benchmark.
- Runtime: [Moonshine Voice v0.1.6](https://github.com/moonshine-ai/moonshine/releases/tag/v0.1.6), official `moonshine-voice-windows-x86_64.tar.gz` SHA-256 `9e33fa88c1dd627314072ffe005af94888515c534cc599617462bc72ed3770f3` (matched release metadata). The archive contains static Moonshine, utility and tokenizer libraries, and an ONNX Runtime 1.23 import library and DLL. Header ABI `30000`, model architecture `MOONSHINE_MODEL_ARCH_TINY_STREAMING`. The native client ran with both the release DLL and Hamnava's locally configured ORT 1.32 DLL when placed beside the executable. It did not test a packaged Hamnava installer or a network-blocked environment.
- Model bundle: English Tiny Streaming `quantized_26_11_02`; all eight files used matched the size and CRC32C in the [v0.1.6 native catalog metadata](https://github.com/moonshine-ai/moonshine/blob/v0.1.6/core/moonshine-model-file-metadata.generated.cpp). Inference took an explicit local model directory; no downloader or service was part of the probe. No attention model, diarization, or timestamps were enabled.
- The tagged [upstream license](https://github.com/moonshine-ai/moonshine/blob/v0.1.6/LICENSE) identifies streaming STT models and runtime code as MIT; bundling requires the MIT notice and applicable dependency notices, including those for ONNX Runtime. No binaries, model files, or user audio were added to Hamnava.
- The existing Whisper base.en and Silero files matched Hamnava's pinned manifest. `cargo test --locked -p hamnava-audio --test transcription english_fixture_transcribes -- --ignored --exact --nocapture`: one test passed. The 0.80 s test run includes cold load and is **not** a comparable warm decode measurement.

## Probe results

Each warm row is twelve sessions after one recognizer load unless otherwise noted. The native client feeds contiguous 16 kHz mono in 320-sample blocks, calls `moonshine_transcribe_stream` every 3,200 samples, then times `moonshine_stop_stream` plus one final `moonshine_transcribe_stream`. Samples are supplied from memory, not paced by real microphone arrival. Flush time excludes queued audio, in-flight calls, focus checks and insertion. With twelve runs, nearest-rank p95 is also the worst observed. The checked-in eSpeak fixture is synthetic; the short SAPI clips are generated in the worktree, not user recordings. For the release-edge cases, the input was trimmed to about 20 ms after its last sample above 30 in absolute signed 16-bit PCM amplitude.

| Fixture and ORT | Flush median | Flush p95 / worst | Result |
| --- | ---: | ---: | --- |
| Hamnava `speech-en.wav`, 1.32 | 1.04 ms | 1.41 ms | Same wrong text in 12/12; expected “regular expression for an email address,” but Moonshine produced “regular act? Reckon for the male act?” |
| Same fixture, bundled 1.23 | 1.16 ms | 1.81 ms | Same error in 12/12. Final-only and 400 ms update cadence also reproduced it with bundled 1.23; this error is not evidence of a stitching or chunk-boundary bug. |
| Silence, bundled 1.23 | 4.80 ms | 5.52 ms | Empty in 12/12. |
| “Send the draft to Sam tomorrow,” trimmed, 1.23 | 46.65 ms | 61.95 ms | Final words present in 12/12. |
| “Call Sam. Call Sam. Buy milk,” trimmed, 1.23 | 29.64 ms | 38.15 ms | Repeated line and final word preserved in 12/12, with recognition errors (“sim,” “By”). |
| “No,” trimmed, 1.32 | 4.97 ms | 6.63 ms | Empty in 12/12. |
| Same trimmed “No” plus 20 ms of generated zero samples, 1.32 | 31.70 ms | 36.05 ms | “No” in 12/12. No extra microphone capture or sleep. |
| About 42 s of speech with pauses, 1.23 (two runs) | 1.96 ms | 2.04 ms | Final words present, but individual in-flight decode calls reached 488 and 670 ms. Those calls did not coincide with release in these runs. |

Model initialization ranged from about 232 to 383 ms in the probe runs; this is model load, not cold release-to-text. No systematic CPU/RAM load profile, network-blocked or installer test, physical hotkey test, or paced end-to-end release comparison was performed.

## Decision before desktop wiring

The plain stop-and-flush path is not safe to ship unchanged: it can mistake a complete short utterance for silence. A fixed amount of zero padding before the final flush recovered the short fixture but did not address the separate eSpeak recognition regression. Long native calls can also obstruct finalization if release happens while one is in flight, despite the near-instant flush seen after those calls have finished. Keep Ask/chat on Whisper regardless.

## Follow-up: paced Tiny versus Small

Same Windows machine, native v0.1.6 probe and configured ORT 1.32. The official English Small Streaming `quantized_26_11_02` bundle's eight files matched upstream sizes and CRC32C; weights and configuration total 142,465,862 bytes (Tiny: 45,398,523). The probe waited for each 20 ms PCM block's scheduled arrival, tracked whether a native decode was running at the scheduled release, and measured through the final transcript. It submitted 320 zero samples at release when padding was enabled, without waiting 20 ms. No mic, UI, or insertion was involved. The short datasets have only three or four repeats per setting; maxima and counts below describe those runs, not stable p95 estimates. The runs were serial, but machine load was not controlled. Different runs of the same configuration exhibited substantial timing variation.

| Fixture and configuration | Tiny release to text | Small release to text | Observation |
| --- | ---: | ---: | --- |
| Trimmed “No,” no padding, 200 ms update requests | 21 ms max | 22 ms max | Both returned no text in 4/4. These are misses, not successful fast transcripts. |
| Same, 20 ms generated zero padding, 200 ms updates | 66 ms max | 118 ms max | Both returned “No” in 4/4. |
| eSpeak fixture, 20 ms padding, 200 ms updates | 283 ms max | 276 ms max | Small got every word in 4/4; Tiny did not. Tiny also failed at 400 ms cadence. |
| Short message, 20 ms padding, 200 ms updates | 551 ms max; 3/4 over 400 ms | 314 ms max; 0/4 over | A decode was in flight at release in all eight runs. Small also exceeded 1 s in three separate unpadded trials; do not attribute this timing difference to padding. |
| 6.60 s long-phrase slice, 20 ms padding, 200 ms updates | 187 ms max; 0/3 over | 460 ms max; 3/3 over | Small's final flush alone took 433–449 ms. |
| Short message, 20 ms padding, 400 ms updates | 140 ms max; 0/4 over | 545 ms max; 3/4 over | This slower update cadence improved Tiny in these runs, not Small. |
| 6.60 s slice, 20 ms padding, 400 ms updates | 236 ms max; 0/3 over | 1,421 ms max; 3/3 over | Release overlapped decoding in 2/3 Tiny and 3/3 Small runs. The slice ends inside a passage and is a latency stress case, not scored as a full phrase. |
| Upstream `beckett.wav`, 20 ms padding (Tiny 400 ms, Small 200 ms) | 16 ms max | 29 ms max | Both retained all words in 3/3, with punctuation differences. Release did not overlap decoding. |

Experimenting with `decode_incomplete_lines=false` reduced time for some short messages but moved enough work to release that the long slice exceeded 400 ms in 2/3 Tiny and 3/3 Small trials. Forcing one ORT thread also missed on that slice in 3/3 for both models. Shifting audio block boundaries with leading silence did not eliminate Small's misses. All waveforms and raw logs remain local to the worktree's ignored execution workspace.

**Gate remains open, not passed.** Small beats Tiny on the eSpeak fixture and some names, but missed the entire 400 ms desktop budget on decoder work alone. Tiny plus 20 ms padding and 400 ms updates is the best candidate for a larger, varied speech benchmark with randomized release alignment, including loaded runs. Its repeat/name and eSpeak errors mean this small set does not establish acceptable recognition, and the probe does not measure visible insertion. No default or desktop implementation is approved by these numbers.
