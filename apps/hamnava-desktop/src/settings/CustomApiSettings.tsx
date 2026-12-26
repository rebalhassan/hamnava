import type { JSX, ReactNode } from "react";
import { Field } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Textarea } from "@/components/ui/textarea";
import { customApiPreset, defaultCustomApi, type CustomApiConfig, type CustomApiFormat } from "../types/customApi";

interface Props {
  config?: CustomApiConfig;
  onChange: (config: CustomApiConfig) => void;
  hideModelInput?: boolean;
}

/** Fixed endpoint and declarative mappings; credentials never enter this component. */
export function CustomApiSettings({
  config: saved,
  onChange,
  hideModelInput = false,
}: Props): JSX.Element {
  const config = saved ?? defaultCustomApi();
  const update = (patch: Partial<CustomApiConfig>): void => {
    const changedEndpoint = patch.endpoint !== undefined && patch.endpoint !== config.endpoint;
    onChange({ ...config, ...patch, ...(changedEndpoint ? { disclosure_acknowledged: false, disclosure_endpoint: "" } : {}) });
  };
  const generic = config.format === "json" || config.format === "sse" || config.format === "ndjson";
  const field = (label: string, key: keyof CustomApiConfig, placeholder?: string, hint?: string): JSX.Element => (
    <Field label={label} htmlFor={`custom-api-${key}`} hint={hint} key={key}>
      <Input id={`custom-api-${key}`} value={String(config[key])} placeholder={placeholder} onChange={(event) => update({ [key]: event.target.value })} />
    </Field>
  );
  const textarea = (label: string, key: "request_template" | "tool_template", rows: number, hint: ReactNode): JSX.Element => (
    <Field label={label} htmlFor={`custom-api-${key}`} hint={hint}>
      <Textarea id={`custom-api-${key}`} className="font-mono text-xs leading-5" rows={rows} value={config[key]} onChange={(event) => update({ [key]: event.target.value })} spellCheck={false} />
    </Field>
  );
  const check = (label: string, checked: boolean, key: "stream" | "tools" | "vision"): JSX.Element => (
    <label className="flex items-center gap-2 text-[13px]">
      <input type="checkbox" className="size-4 accent-foreground" checked={checked} onChange={(event) => update({ [key]: event.target.checked })} />
      {label}
    </label>
  );
  const headerEntries = Object.entries(config.headers);
  const header = (oldName: string, name: string, value: string): void => {
    if (name !== oldName && Object.prototype.hasOwnProperty.call(config.headers, name)) return;
    const headers = Object.fromEntries(headerEntries.map(([key, current]) =>
      key === oldName ? [name, value] : [key, current]));
    update({ headers });
  };
  const addHeader = (): void => {
    let index = headerEntries.length + 1;
    while (Object.prototype.hasOwnProperty.call(config.headers, `X-Header-${index}`)) index += 1;
    update({ headers: { ...config.headers, [`X-Header-${index}`]: "" } });
  };
  return (
    <div>
      <Field label="Presets">
        <div className="flex gap-2">
          <Button type="button" variant="outline" size="sm" onClick={() => onChange(customApiPreset("gemini"))}>Gemini AI Studio</Button>
          <Button type="button" variant="outline" size="sm" onClick={() => onChange(customApiPreset("zai"))}>Z.ai</Button>
        </div>
      </Field>
      {field("Full endpoint URL", "endpoint", "https://example.com/infer", "HTTPS is required except for loopback servers. No URL credentials, query strings, or redirects. Changing the endpoint requires a new key and cloud consent.")}
      {!hideModelInput && field("Model", "model")}
      <Field
        label="API format"
        htmlFor="custom-api-format"
        hint={config.format === "gemini_interactions" ? "Uses your AI Studio key and sends store: false. Hamnava manages context locally."
          : config.format === "open_ai" ? "The URL is used exactly as entered; no path is appended. GLM-5.3 is configured for text and tools, not screenshots." : undefined}
      >
        <NativeSelect id="custom-api-format" value={config.format} onChange={(event) => update({ format: event.target.value as CustomApiFormat })}>
          <option value="json">Custom JSON response</option>
          <option value="sse">Custom SSE / JSON events</option>
          <option value="ndjson">Custom newline-delimited JSON</option>
          <option value="open_ai">OpenAI chat format (including Z.ai)</option>
          <option value="gemini_interactions">Gemini Interactions</option>
        </NativeSelect>
      </Field>
      {!generic && <Field label="Streaming">{check("Stream replies", config.stream, "stream")}</Field>}
      {field("Authentication header", "auth_header", "Authorization")}
      {field("Authentication prefix", "auth_prefix", "Bearer ", "Leave the authentication header empty for an unauthenticated endpoint. Keep all credentials in the API key field below, not in headers or templates.")}
      <Field label="Additional headers" description="Non-secret only.">
        <details className="space-y-3">
          <summary className="cursor-pointer text-[13px]">Additional non-secret headers</summary>
          {headerEntries.map(([name, value], index) => (
            <div key={index} className="space-y-2 rounded-xl bg-card p-4">
              <Label htmlFor={`custom-api-header-name-${index}`} className="text-xs">Header {index + 1} name</Label>
              <Input id={`custom-api-header-name-${index}`} value={name} onChange={(event) => header(name, event.target.value, value)} />
              <Label htmlFor={`custom-api-header-value-${index}`} className="text-xs">Header {index + 1} value</Label>
              <Input id={`custom-api-header-value-${index}`} value={value} onChange={(event) => header(name, name, event.target.value)} />
              <Button type="button" variant="ghost" size="sm" onClick={() => { const headers = { ...config.headers }; delete headers[name]; update({ headers }); }}>Remove header {index + 1}</Button>
            </div>
          ))}
          <Button type="button" variant="outline" size="sm" onClick={addHeader}>Add header</Button>
        </details>
      </Field>
      <Field label="Capabilities" hint="Verify these capabilities for your selected model. Unsupported agent or screenshot requests fail visibly instead of silently dropping data. Quotas and free access are controlled by the provider.">
        {check("Supports agent tool calls", config.tools, "tools")}
        {check("Supports screenshots", config.vision, "vision")}
      </Field>
      <Field label="Context window (tokens)" htmlFor="custom-api-max_context">
        <Input id="custom-api-max_context" type="number" min={1} max={4294967295} value={config.max_context} onChange={(event) => update({ max_context: Number(event.target.value) })} />
      </Field>
      {generic && <>
        {textarea("Request JSON template", "request_template", 9, <>Use placeholders as whole JSON string values. Available: {"{{model}}, {{system_prompt}}, {{user_text}}, {{max_tokens}}, {{messages}}, {{tools}}, {{image_base64}}, {{image_data_url}}"}. They preserve JSON types and escaping. User text includes memory context; retain the system prompt.</>)}
        {field("Response text pointer", "text_pointer", "/answer/text")}
        {field("Completion flag / reason pointer (optional)", "done_pointer", "/done", "Mappings are JSON Pointers, e.g. /choices/0/text. SSE needs [DONE] or a mapped completion flag/reason. NDJSON can finish at EOF when no completion pointer is set.")}
        {config.tools && <>
          {textarea("Tool definition JSON template", "tool_template", 5, <>Per-tool placeholders: {"{{tool_name}}, {{tool_description}}, {{tool_parameters}}"}. Generic streams must return complete tool arguments; fragmented protocols need a native adapter.</>)}
          {field("Tool calls array pointer", "tool_calls_pointer")}
          {field("Tool ID pointer (within each call)", "tool_id_pointer")}
          {field("Tool name pointer (within each call)", "tool_name_pointer")}
          {field("Tool arguments pointer (within each call)", "tool_arguments_pointer")}
        </>}
        <Field label="Token usage">
          <details className="space-y-3"><summary className="cursor-pointer text-[13px]">Optional token usage mappings</summary>
            {field("Input tokens pointer", "input_tokens_pointer")}
            {field("Output tokens pointer", "output_tokens_pointer")}
          </details>
        </Field>
      </>}
    </div>
  );
}
