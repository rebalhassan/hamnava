import type { JSX } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { openHelpLink } from "../../bridge/coreCommands";
import { CustomApiSettings } from "../../settings/CustomApiSettings";
import { useProviderModelSetup } from "./useProviderModelSetup";
import type { AppConfig, ProviderId } from "../../types/core";
import { ModelSelector } from "./ModelSelector";
import { ANTHROPIC_LEVELS, COMPAT_LEVELS, ThinkingLevel } from "./ThinkingLevel";

const PROVIDERS: { id: ProviderId; label: string; hint: string }[] = [
  { id: "ollama", label: "Ollama", hint: "Local, private" },
  { id: "anthropic", label: "Anthropic", hint: "Cloud" },
  { id: "open_ai_compat", label: "OpenAI-compatible", hint: "OpenAI, OpenRouter, etc." },
  { id: "custom_api", label: "Custom API", hint: "Gemini, Z.ai, or your own" },
];

const OPENAI_URL = "https://api.openai.com/v1";
const OPENROUTER_URL = "https://openrouter.ai/api/v1";

type Help = { text: string; links: { link: string; label: string }[] };

/** Where to get a key (or a local model) for the chosen provider. */
function helpFor(config: AppConfig): Help | null {
  const { active, openai_compat, custom_api } = config.provider;
  if (active === "ollama")
    return {
      text: "Runs on your computer, free and private. Install Ollama, then pull a vision model so Hamnava can see your screen.",
      links: [
        { link: "ollama_download", label: "Download Ollama" },
        { link: "ollama_vision", label: "Vision models" },
      ],
    };
  if (active === "anthropic")
    return {
      text: "Sign in to the Claude Console, add a little credit under Billing, then create a key under API keys and paste it below.",
      links: [
        { link: "anthropic_keys", label: "Get an Anthropic key" },
        { link: "anthropic_docs", label: "Docs" },
      ],
    };
  if (active === "open_ai_compat" && openai_compat.base_url === OPENAI_URL)
    return {
      text: "Sign in to the OpenAI Platform, add credit under Billing, then create a secret key and paste it below.",
      links: [
        { link: "openai_keys", label: "Get an OpenAI key" },
        { link: "openai_docs", label: "Docs" },
      ],
    };
  if (active === "open_ai_compat" && openai_compat.base_url === OPENROUTER_URL)
    return {
      text: "One OpenRouter key reaches many models. Create a key, then pick a model that accepts images.",
      links: [
        { link: "openrouter_keys", label: "Get an OpenRouter key" },
        { link: "openrouter_docs", label: "Docs" },
      ],
    };
  if (active === "custom_api" && custom_api?.format === "gemini_interactions")
    return {
      text: "Create a free key in Google AI Studio and paste it below.",
      links: [{ link: "gemini_keys", label: "Get a Gemini key" }],
    };
  return null;
}

interface Props {
  config: AppConfig;
  needsKey: boolean;
  apiKey: string;
  onApiKey: (value: string) => void;
  onProvider: (patch: Partial<AppConfig["provider"]>) => void;
  credentialRevision?: number;
  savedCredentialRevision?: number;
}

/** Provider choice, connection fields, and model discovery controls. */
export function ProviderSection({
  config,
  needsKey,
  apiKey,
  onApiKey,
  onProvider,
  credentialRevision = 0,
  savedCredentialRevision = 0,
}: Props): JSX.Element {
  const { active, customPreset, currentModel, ready, sourceKey, fetchModels, verifyModel } =
    useProviderModelSetup(config, apiKey, credentialRevision, savedCredentialRevision);
  const customApi = config.provider.custom_api;
  const help = helpFor(config);
  const usePreset = (base_url: string, model: string): void => {
    if (config.provider.openai_compat.base_url !== base_url) onApiKey("");
    onProvider({
      openai_compat: {
        ...config.provider.openai_compat,
        base_url,
        // A model from another service would not exist here.
        model: config.provider.openai_compat.base_url === base_url ? config.provider.openai_compat.model : model,
      },
    });
  };
  const selectModel = (model: string): void => {
    if (active === "ollama")
      onProvider({ ollama: { ...config.provider.ollama, model } });
    else if (active === "anthropic")
      onProvider({ anthropic: { ...config.provider.anthropic, model } });
    else if (active === "open_ai_compat")
      onProvider({ openai_compat: { ...config.provider.openai_compat, model } });
    else if (customApi)
      onProvider({ custom_api: { ...customApi, model } });
  };
  const modelSelector =
    active !== "custom_api" || customPreset ? (
      <ModelSelector
        value={currentModel}
        ready={ready}
        sourceKey={sourceKey}
        onFetch={fetchModels}
        onVerify={verifyModel}
        onSelect={selectModel}
      />
    ) : null;

  return (
    <Section
      id="provider-heading"
      title="Provider"
      description="Choose where Hamnava's replies come from."
    >
      {config.provider.credits_enabled && <p className="mb-4 text-[13px] text-muted-foreground">Starter credits are on. Turn them off in Hamnava account to use these settings.</p>}
      <fieldset disabled={config.provider.credits_enabled} className="min-w-0">
      <div
        role="radiogroup"
        aria-label="Provider"
        className="mb-6 grid grid-cols-2 gap-2"
      >
        {PROVIDERS.map((provider) => (
          <button
            key={provider.id}
            type="button"
            role="radio"
            aria-checked={active === provider.id}
            onClick={() => {
              onApiKey("");
              onProvider({ active: provider.id });
            }}
            className={cn(
              "flex flex-col items-start gap-0.5 rounded-2xl bg-card px-4 py-3 text-left transition-[background-color,box-shadow] duration-200 hover:bg-accent",
              active === provider.id &&
                "bg-accent ring-2 ring-primary",
            )}
          >
            <span className="text-[13px] font-medium">{provider.label}</span>
            <small className="text-xs text-muted-foreground">
              {provider.hint}
            </small>
          </button>
        ))}
      </div>

      {help && (
        <div className="mb-6 rounded-2xl bg-card px-4 py-3 text-[13px]">
          <p className="text-muted-foreground">{help.text}</p>
          <div className="mt-2 flex flex-wrap gap-2">
            {help.links.map(({ link, label }) => (
              <Button
                key={link}
                type="button"
                variant="outline"
                size="sm"
                onClick={() => void openHelpLink(link)}
              >
                {label} ↗
              </Button>
            ))}
          </div>
        </div>
      )}

      {active === "ollama" && (
        <>
          <Field label="Endpoint" htmlFor="ollama-endpoint">
            <Input
              id="ollama-endpoint"
              value={config.provider.ollama.endpoint}
              onChange={(evt) =>
                onProvider({
                  ollama: { ...config.provider.ollama, endpoint: evt.target.value },
                })
              }
            />
          </Field>
          {modelSelector}
        </>
      )}

      {active === "anthropic" && (
        <>
          {modelSelector}
          <ThinkingLevel
            levels={ANTHROPIC_LEVELS}
            value={config.provider.anthropic.effort}
            onChange={(effort) => onProvider({ anthropic: { ...config.provider.anthropic, effort } })}
          />
        </>
      )}

      {active === "open_ai_compat" && (
        <>
          <Field label="Presets">
            <div className="flex gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => usePreset(OPENAI_URL, "")}
              >
                OpenAI
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => usePreset(OPENROUTER_URL, "openai/gpt-4o-mini")}
              >
                OpenRouter
              </Button>
            </div>
          </Field>
          <Field label="Base URL" htmlFor="compat-base-url">
            <Input
              id="compat-base-url"
              placeholder="https://openrouter.ai/api/v1"
              value={config.provider.openai_compat.base_url}
              onChange={(evt) => {
                onApiKey("");
                onProvider({
                  openai_compat: {
                    ...config.provider.openai_compat,
                    base_url: evt.target.value,
                  },
                });
              }}
            />
          </Field>
          {modelSelector}
          <ThinkingLevel
            levels={COMPAT_LEVELS}
            value={config.provider.openai_compat.effort ?? null}
            onChange={(effort) => onProvider({ openai_compat: { ...config.provider.openai_compat, effort } })}
          />
          {config.provider.openai_compat.base_url === OPENAI_URL && (
            <Field
              label="Speed"
              htmlFor="openai-fast"
              hint="Fast mode uses OpenAI's priority processing: quicker replies, billed at a higher rate. Models without it run at standard speed."
            >
              <div className="flex items-center gap-3">
                <Switch
                  id="openai-fast"
                  checked={config.provider.openai_compat.fast ?? false}
                  onCheckedChange={(fast) =>
                    onProvider({ openai_compat: { ...config.provider.openai_compat, fast } })
                  }
                />
                <label htmlFor="openai-fast" className="text-[13px]">
                  Fast mode
                </label>
              </div>
            </Field>
          )}
        </>
      )}

      {active === "custom_api" && (
        <CustomApiSettings
          config={config.provider.custom_api}
          hideModelInput={customPreset !== null}
          onChange={(custom_api) => {
            if (custom_api.endpoint !== config.provider.custom_api?.endpoint)
              onApiKey("");
            onProvider({ custom_api });
          }}
        />
      )}
      {active === "custom_api" && modelSelector}

      {needsKey && (
        <Field
          label="API key"
          htmlFor="provider-api-key"
          guide="provider-key"
          hint="Stored in your system keychain. It is never shown again."
        >
          <Input
            id="provider-api-key"
            type="password"
            autoComplete="off"
            placeholder="Paste a new key to replace the stored one"
            value={apiKey}
            onChange={(evt) => onApiKey(evt.target.value)}
          />
        </Field>
      )}
      </fieldset>
    </Section>
  );
}
