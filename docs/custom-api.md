# Connect a custom AI API

Open **Settings → Provider → Custom API**. Existing Ollama, Anthropic and OpenAI-compatible settings still work as before.

## Gemini AI Studio

1. Select **Gemini AI Studio**.
2. Check the model identifier against the models available to your account.
3. Paste your AI Studio API key into **API key**, then save.
4. On your first chat or agent request, review and confirm the displayed destination.

The preset uses `https://generativelanguage.googleapis.com/v1beta/interactions`, `x-goog-api-key`, native function calling and screenshot inputs. It sends `store: false` and does not use server-side conversation IDs. This setting does not replace Google's general data-use policy; review that policy for your account tier.

## Z.ai

Select **Z.ai**, check the model, enter your key and save. The preset uses the full endpoint `https://api.z.ai/api/paas/v4/chat/completions`, Bearer authentication and `Accept-Language: en-US,en`.

GLM-5.3 is configured for text and tools, not screenshots. Full desktop agent tasks that need to observe the screen require a vision-capable model/API; Gemini is the provided vision preset. You can also use a text-only model for supported text/MCP tasks. Only enable **Supports screenshots** after verifying your selected model supports them.

Hamnava does not provide or guarantee free tokens. Model availability, pricing, rate limits and free quotas are controlled by each provider.

## Another HTTP/JSON endpoint

Enter the **full endpoint URL**: Hamnava does not append a path. Choose a native adapter when your API uses that format; otherwise choose custom JSON, SSE or newline-delimited JSON.

For generic formats, describe the body using JSON with whole-value placeholders:

```json
{
  "model": "{{model}}",
  "instruction": "{{system_prompt}}",
  "prompt": "{{user_text}}",
  "limit": "{{max_tokens}}"
}
```

`{{max_tokens}}` becomes a JSON number, not a quoted number. Strings are escaped by the JSON serializer; prompt contents cannot inject extra body fields. Partial interpolation, executable scripts and placeholders inside object keys are not supported.

Available request placeholders:

- `{{model}}`: configured model string.
- `{{system_prompt}}`: Hamnava's product-owned system prompt; preserve it.
- `{{user_text}}`: current user/agent text including any memory context.
- `{{max_tokens}}`: maximum output tokens as an integer.
- `{{messages}}`: OpenAI-style system/user messages, including an image when attached.
- `{{tools}}`: array built from the tool definition template.
- `{{image_base64}}`, `{{image_data_url}}`: attached JPEG data, or JSON null when no image is attached.

For a reply such as `{"answer":{"text":"Hello"}}`, set **Response text pointer** to `/answer/text`. JSON Pointers support array indices (`/choices/0/text`) and escaped property names (`~0` for `~`, `~1` for `/`).

SSE must send JSON `data:` frames followed by `[DONE]`, or set a mapped completion field to `true` or a non-empty reason string. NDJSON can finish at EOF when no completion pointer is configured. Native adapters handle their providers' completion events.

### Agent tools on generic APIs

Enable **Supports agent tool calls** only if the API/model can call functions. Include `"functions": "{{tools}}"` (or your API's equivalent field) in the request template. The per-tool JSON template must preserve `{{tool_name}}` and `{{tool_parameters}}`; it can also use `{{tool_description}}`.

Configure a response pointer for the array of complete calls, then pointers within each call for its name and arguments. An ID pointer is optional; Hamnava assigns a local ID when the endpoint omits one. Arguments must be an object or a string encoding a JSON object. Generic streams support complete calls per frame—not arbitrary partial argument protocols. The Gemini and OpenAI native adapters reassemble their respective partial protocols.

All normalized calls still pass through Hamnava's existing schema validation, tool permissions and confirmation policy. New API settings cannot grant desktop or MCP permissions. Unsupported tool or screenshot requests fail visibly.

## Networking and credentials

- HTTPS is required for remote destinations; HTTP is permitted only for explicit loopback URLs.
- URL credentials, query strings, fragments and dynamic URL templates are rejected. APIs requiring authentication/query parameters, multipart bodies, WebSockets or custom signing need a future adapter; this is not a universal protocol interpreter.
- Redirects and environment proxy routing are disabled. Remote DNS results cannot target local/private/link-local or other prohibited addresses. TLS certificate verification remains enabled.
- Request timeout: 60 seconds. Replies, individual frames and tool buffers have size limits.
- Put secrets only in **API key**. Hamnava stores the credential in the OS keychain, bound to the exact endpoint; it never returns the key to Settings or saves it to configuration.
- Supplemental headers are for non-secret metadata. Recognized authentication/cookie headers and transport overrides are rejected there.
- Changing the endpoint requires a new key and renewed disclosure. An active request keeps the destination it was created with.

Authentication failures, rate limits, malformed responses and unsupported capabilities are reported without echoing response bodies or credentials into error logs.
