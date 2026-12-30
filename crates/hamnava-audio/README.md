# Voice input and output

## Local voice input

English-only, CPU Whisper transcription. Audio stays in bounded process memory; only reviewed text and an optional user-selected snip enter normal chat.

Build prerequisites on Linux: ALSA development files, C/C++ compiler, CMake and libclang. The existing Wayland backend additionally needs PipeWire development files. Fedora: `dnf install alsa-lib-devel cmake clang clang-devel ninja-build pipewire-devel`. Windows uses the cpal WASAPI backend. Windows builds also need MSVC C++ Build Tools, a Windows SDK, CMake and LLVM/libclang; set `LIBCLANG_PATH` to the directory containing `libclang.dll` (normally `C:\Program Files\LLVM\bin`).

The workspace backports bindgen's LLVM 22 forward-declaration fix in `vendor/bindgen`; see its `PATCH.md`. This fixes `whisper_full_params` becoming an `_address`-only placeholder (71 E0609 errors) without upgrading Whisper. Do not disable binding generation on Windows: bundled Linux bindings are not a portable ABI substitute. After pulling the fix, run `cargo clean -p whisper-rs-sys` and `cargo clean -p whisper-rs` from the workspace root, then rebuild using the same MSVC toolchain as before. These commands remove only generated build artifacts, not models or application data.

### Windows ONNX Runtime selection

The pinned `ort`/`ort-sys` bindings request **C API 18** (ORT 1.18). A newer runtime must still supply that API; compatibility is checked by API negotiation, not the archive's filename. If a downloaded 1.30.0 package produces an error saying **Current ORT Version: 1.17.1**, the process is loading an older library, not that selected package. The desktop build now refreshes selected ORT DLLs beside the executable and in `deps`/`examples`, including when `ORT_LIB_LOCATION` points directly at the SDK's `lib` directory. A missing API returns a setup error before `ort` can assert on a null table.

Close Hamnava before rebuilding. In PowerShell, select your extracted official Windows SDK (use the matching CPU architecture). `setx` alone changes **future** terminals, not the current process:

```powershell
# Replace this example with the `lib` folder of your extracted SDK.
$env:ORT_LIB_LOCATION = "C:\\SDKs\\onnxruntime-win-x64-1.30.0\\lib"
setx ORT_LIB_LOCATION "$env:ORT_LIB_LOCATION"
Test-Path "$env:ORT_LIB_LOCATION\\onnxruntime.dll"
# Run from the repository root, then rerun your normal desktop build command.
cargo clean -p ort-sys
cargo clean -p hamnava
```

To run the tests on Windows, first run `cargo test --workspace --all-features --no-run` and then `tools/ci/ort_beside_tests.ps1`. Otherwise they load the older copy in System32.

`Test-Path` should return `True`. Use the `lib` folder rather than the SDK root: with recent Cargo versions the root can make `ort-sys` stop with "The system cannot find the path specified". Copy errors stop the build rather than silently retaining a stale DLL; close any running Hamnava process if the file is locked. Do not replace application models or edit the Cargo registry. This is a build/runtime selection repair, not an ORT/Whisper dependency upgrade. Automated Linux tests do not certify Windows DLL loading, WebView2 or physical hotkey/microphone behavior.

### Capture and inference

Default features are `capture,inference`. Linux input builds need ALSA development files, a C/C++ compiler, CMake and libclang; the Wayland backend also needs PipeWire development files. Windows capture uses WASAPI. Disable default features for configuration/buffer APIs without native microphone/inference dependencies.

Input conversion averages channels over rational 16-kHz intervals, independently of callback chunk boundaries. Supported input formats: f32, i16, u16, 8–192 kHz, 1–32 channels. Unsupported formats fail explicitly. Capture/PCM and application-owned conversion state are wiped on drop. OS microphone buffers and inference-library scratch cannot be promised securely erased. No user audio/transcript is logged or written to disk.

On a shared Ryzen 5 3450U debug fixture, twenty quantized-model replays retained zero application-owned samples and at most one Whisper context. Peak standalone RSS was 547400 KiB (~535 MiB), versus 18192 KiB baseline; after simulated idle unloading RSS remained 94060 KiB. Warm replay medians were 3435 ms (base) and 35956 ms (small), under concurrent build/swap pressure, not desktop capture/release timings. Physical desktop latency/RAM/privacy and idle acceptance remain unverified.

Lifecycle counters are opt-in (`test-observers`). For the approved real-model fixture, set `HAMNAVA_TEST_MODELS` to independently verified manifest artifacts, then run `cargo test -p hamnava-audio --features test-observers --test lifecycle inference::twenty_real_model_replays_release_pcm_switch_and_idle_unload -- --ignored --exact --nocapture`. Require one executed test, not a zero-test filter.

## Cohere Transcribe 2 dictation

The optional `cohere` feature runs [Cohere Transcribe 2 Nano](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano) (450M, Apache-2.0) through the [`transcribe-cpp`](https://crates.io/crates/transcribe-cpp) bindings on the CPU. It needs CMake and a C++ toolchain at build time. transcribe.cpp is built as shared libraries (`transcribe.dll` plus its own `ggml*.dll`), which the build copies next to Cargo's binaries, examples and tests; an installer must ship them beside the executable. The pinned model is the `Q5_K_M` GGUF from `handy-computer/cohere-transcribe-2.0-nano-gguf` (386 MB; 1.59% LibriSpeech test-clean WER, the same as Q8_0 and BF16); [`cohere-model-manifest.json`](cohere-model-manifest.json) records its immutable URL, size and SHA-256. The library verifies both before loading and never downloads at inference time. Decoding uses half the logical CPUs, at most six: the library default also spreads onto hybrid CPUs' efficiency cores and was about 1.5x slower and erratic. On an i7-12800H the warm decode takes about 235 ms for a 3.7 s take and 830 ms for 16 s.

The model is not streaming, so dictation (`CohereMicWorker`, features `capture` and `inference`) and Ask voice input both decode through `CohereChunkEngine` and `RollingTranscript` while the recording continues. Silero scores each 32 ms frame, and:

- each stretch that ends in a clear pause (480 ms, or 256 ms once the stretch is 6 s long) is decoded on its own;
- after 160 ms of quiet the open stretch is decoded early. If nothing more is said, that text is the result; if speech resumes, it is thrown away;
- silence around the speech in a stretch is trimmed using those scores.

With the language detected automatically, or in Japanese or Chinese, a recording is never cut, only decoded early. The `clean` transcript style removes fillers and false starts.

Wait from release to text on an i7-12800H, for synthetic speech fed in real time (dev build). A decode of either whole clip takes about 650 to 700 ms:

| Release after the last word | 10.7 s with two pauses | 9.9 s without a pause |
|---|---|---|
| 50 ms | 320 ms | 725 ms |
| 300 ms | 215 ms | 575 ms |
| 600 ms | 12 ms | 275 ms |

Dictation keeps the whole take (up to 60 s) and decodes it once if rolling fails or hears no speech; near-silent takes return no text without running the model. It needs no Whisper model, and without Silero it decodes once after the recording. A queue overflow, missing block, or unclean seal causes an error rather than a partial transcript. The desktop caller must still acquire its shared microphone lease and own the hotkey, focus check, and result routing.

For Ask, a turn decodes with the model the caller names. Cohere is used only when it is the one picked, in the language chosen in Settings; Whisper is always English. If Cohere is picked but is not installed or fails to load, the turn falls back to an installed Whisper model. The pinned GGUF reports no token probabilities, so its transcripts carry confidence 1.0. A decode in progress is not interrupted by cancellation; it is checked before and after each stretch. The real-model tests are ignored by default: set `HAMNAVA_TEST_MODELS` (Silero) and `HAMNAVA_TEST_COHERE` (the GGUF's folder), and optionally `HAMNAVA_TEST_CLIP` (a 16 kHz mono WAV of synthetic speech), then run `cargo test -p hamnava-audio --features cohere --test cohere_rolling -- --ignored --nocapture`.

Whisper (`whisper-rs-sys`) statically links its own, older ggml. Two static ggml copies fail to link (LNK2005), and a single shared copy would put one engine on the other's ABI, so transcribe.cpp stays in its DLLs. `examples/dictation_bench.rs` runs both engines in one process to check they coexist and to compare speed:

```bash
cargo run --release -p hamnava-audio --features cohere --example dictation_bench -- \
  --runs 5 cohere=path/to/cohere-transcribe-2.0-nano-Q5_K_M.gguf whisper=path/to/ggml-small.en-q5_1.bin
```

## ElevenLabs voice output

`tts` adds fixed-origin ElevenLabs transport, voice metadata and Markdown-to-prose normalization. `output` enables `tts` and native CPAL playback. Neither enables Whisper/ONNX or capture. A standalone output consumer uses:

```toml
hamnava-audio = { path = "../hamnava-audio", default-features = false, features = ["tts", "output"] }
```

The desktop, not the library, authorizes normally completed native assistant snapshots. Set up **Voice output — ElevenLabs** in Settings: save an independent key, acknowledge its cloud disclosure, explicitly refresh/select a voice, and optionally click Preview. Automatic preference defaults on but missing key/consent/voice produces no synthesis. Selection, mount, toggle and reopening never replay answers or synthesize. Voice input remains local and editable before explicit submission.

Only normalized assistant prose (up to 4000 Unicode scalar characters per request; longer replies are split between sentences) or the fixed backend Preview phrase goes to `https://api.elevenlabs.io:443`. The fixed model is `eleven_flash_v2_5`; streaming requests select `pcm_24000`. No history, screenshots, microphone audio, stitching fields, browser audio/fetch, custom endpoints, temporary audio files, voice/model fallback or automatic paid retries. Keys live in the platform secret service; no file fallback/read-back IPC. Voice names are untrusted plain text; cursor/account metadata stays native and is not cached on disk.

PCM is headerless mono signed 16-bit little-endian, 24 kHz. Network chunks are not frames; odd final bytes and empty/malformed streams fail. Supported default-output formats are converted with continuous resampling/channel duplication. Resolve output capability before POST. Generic `audio/mpeg` API documentation does not establish the actual selected encoding; funded physical smoke remains required.

The playable queue is bounded to 48000 f32 source samples (192000 bytes, two seconds). Prefill is at most 2400 samples (100 ms), or EOF for shorter clips. Backpressure bounds the producer; callback work is nonblocking and emits silence on underrun. Per-generation limits: 2880000 samples / 5760000 wire bytes and 120 seconds wall lifetime. The HTTP client independently retains its 60-second timeout; error bodies are bounded to 16 KiB, catalogue pages to 1 MiB / 200 entries, cursors to 2048 bytes, catalogue sequences to 20 pages / 1000 unique voices.

Stop cancels only speech. New prompt, accepted capture, configuration/account changes and owner closure invalidate eligible work. Capture waits for output cleanup acknowledgement and holds exclusivity through transcription. HTTP/output tasks and blocking/native worker registries are owned; late generations cannot reactivate playback. Cleanup timeout retains exclusivity rather than opening the microphone over a live output worker.

Application-owned PCM/conversion/text buffers are zeroized where accessible. OS/driver/TLS/allocator copies and provider retention are not guaranteed erased. Local cancellation cannot recall remote processing, credits or driver-buffered audio. Ordinary account retention applies; no enterprise-only zero-retention parameter is forced.

Mocks do not prove live codec integrity, audible streaming, physical cancellation latency or desktop RSS. Release acceptance remains open until separately authorized Windows 11 and KDE Wayland account/device checks.
