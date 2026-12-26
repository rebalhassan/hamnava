export type CustomApiFormat = "json" | "sse" | "ndjson" | "open_ai" | "gemini_interactions";

/** Credential-free mirror of hamnava_llm::CustomApiConfig. */
export interface CustomApiConfig {
  endpoint: string;
  model: string;
  format: CustomApiFormat;
  stream: boolean;
  auth_header: string;
  auth_prefix: string;
  headers: Record<string, string>;
  request_template: string;
  tool_template: string;
  text_pointer: string;
  done_pointer: string;
  tool_calls_pointer: string;
  tool_id_pointer: string;
  tool_name_pointer: string;
  tool_arguments_pointer: string;
  input_tokens_pointer: string;
  output_tokens_pointer: string;
  tools: boolean;
  vision: boolean;
  max_context: number;
  disclosure_acknowledged: boolean;
  disclosure_endpoint: string;
}

export function defaultCustomApi(): CustomApiConfig {
  return {
    endpoint: "", model: "", format: "json", stream: true,
    auth_header: "Authorization", auth_prefix: "Bearer ", headers: {},
    request_template: JSON.stringify({ model: "{{model}}", system: "{{system_prompt}}", input: "{{user_text}}", max_tokens: "{{max_tokens}}", tools: "{{tools}}" }, null, 2),
    tool_template: JSON.stringify({ name: "{{tool_name}}", description: "{{tool_description}}", parameters: "{{tool_parameters}}" }, null, 2),
    text_pointer: "/text", done_pointer: "", tool_calls_pointer: "/tool_calls",
    tool_id_pointer: "/id", tool_name_pointer: "/name", tool_arguments_pointer: "/arguments",
    input_tokens_pointer: "", output_tokens_pointer: "", tools: false, vision: false,
    max_context: 32768, disclosure_acknowledged: false, disclosure_endpoint: "",
  };
}

export function customApiPreset(preset: "gemini" | "zai"): CustomApiConfig {
  const defaults = defaultCustomApi();
  return preset === "gemini"
    ? { ...defaults, endpoint: "https://generativelanguage.googleapis.com/v1beta/interactions", model: "gemini-3.8-flash", format: "gemini_interactions", auth_header: "x-goog-api-key", auth_prefix: "", tools: true, vision: true }
    : { ...defaults, endpoint: "https://api.z.ai/api/paas/v4/chat/completions", model: "glm-5.3", format: "open_ai", headers: { "Accept-Language": "en-US,en" }, tools: true };
}
