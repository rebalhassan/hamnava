# Custom API support

Approved scope: configurable HTTP/JSON LLM endpoints, with Gemini Interactions and Z.ai presets, preserving existing providers and agent safety. The user explicitly authorized implementation and tests, and requested a separate GPT-Luna agent to run the entire test suite. Do not touch the concurrent agent's abort/hotkey work.

## Architecture

Add a fourth provider, `custom_api`. Its configuration lives in hamnava-llm and is carried by hamnava-core into the provider registry. A fixed endpoint, model, authentication header/prefix, non-secret headers, response format, JSON templates, JSON Pointer mappings, and explicit tools/vision capabilities describe the integration. Existing providers remain unchanged.

Formats: complete JSON, SSE with JSON data, NDJSON, OpenAI chat, and Gemini Interactions. Generic formats support complete tool-call objects, not arbitrary incremental tool protocols. Dedicated OpenAI and Gemini decoders accumulate their native tool fragments. Native adapters serialize product-owned system prompts, context, tool schemas, and supported screenshots. Generic placeholders substitute entire JSON values, never raw strings; a per-tool template can transform tool schemas.

Z.ai preset: fixed chat/completions URL, Bearer auth, Accept-Language, GLM-5.3, tools enabled, vision disabled (use a verified vision model before enabling). Gemini preset: Interactions URL, x-goog-api-key, Gemini-3.8-flash, tools and vision enabled, streaming, store=false. Model availability, prices, free quotas and capability accuracy remain provider/model dependent.

## Security

All product egress uses hamnava-net's process-wide rustls client and AllowedHost. Custom policy admits only the configured origin. No redirects, proxy bypass, executable adapters, URL interpolation, URL credentials, or URL query/fragment authentication. This first implementation rejects query strings entirely; endpoints requiring query parameters need a future safe extension.

Connection-time DNS resolution uses the same vetted address set for connecting; reject private, link-local, loopback, mapped-private, multicast and special-use answers for remote hostnames. Only explicit loopback URLs and the literal localhost name get the local HTTP exemption. Keep certificate verification and the 60-second request timeout.

Credentials are keychain-only and bound to the exact endpoint to prevent accidental key forwarding after a preset/endpoint change. Static headers cannot carry recognized auth/cookie headers or override transport headers. Auth header values must validate and remain sensitive. Custom provider errors never echo response bodies, request bodies, credentials, or untrusted JSON values into logs.

Cloud acknowledgement is bound to the exact endpoint; changing it invalidates consent. Settings cannot grant consent. Active runs retain their immutable provider snapshot. New providers do not change agent confirmations, available tools, or abort lifecycle; unsupported tool/vision requests fail visibly rather than being silently dropped.

Limits: 1 MiB frames, 16 MiB total responses, 256 KiB accumulated tool arguments, 128 pending tool calls, 64 KiB templates/config headers and bounded nesting. Malformed JSON, incomplete tool calls, missing required response fields and truncated streams fail closed.

## UI and validation

A separate CustomApiSettings component integrates minimally into Settings. Preset buttons prefill editable values. Generic modes expose request/tool templates and text/done/tool JSON Pointer mappings, with explanatory examples. Credentials use the existing password field and keychain command. Saving validates server-side before persisting. Config fields have backward-compatible defaults.

## Implementation and tests

1. Network policy and guarded DNS, with unsafe URL and DNS-answer tests.
2. Custom config, structural templates and bounded wire decoders, with synthetic fixtures and fragmented-stream tests.
3. Provider registry, core mapping, endpoint-bound credentials and disclosure, with regression tests.
4. Settings component and preset tests; minimal edits to shared files.
5. Focused checks, then launch openai-codex/gpt-6-luna as a separate Pi CLI process to run frontend tests/build/layout plus Rust workspace all-feature tests, no-default-feature tests, doc tests, and clippy. Report blocked commands and failures; no edits by the testing agent.

Live provider tests require user-supplied keys and quotas. Automated tests use local HTTP fixtures rather than spend tokens or send desktop data to cloud endpoints.
