import { useEffect, useMemo, useState } from "react";
import { fetchProviderModels, modelCredentialsAvailable, probeProviderModelVision } from "../../bridge/modelSetup";
import { customApiPreset, type CustomApiConfig } from "../../types/customApi";
import type { AppConfig } from "../../types/core";

function matchingCustomPreset(
  config?: CustomApiConfig,
): "gemini" | "zai" | null {
  if (!config) return null;
  for (const presetName of ["gemini", "zai"] as const) {
    const preset = customApiPreset(presetName);
    const headers = (value: Record<string, string>): string =>
      JSON.stringify(Object.entries(value).sort(([left], [right]) => left.localeCompare(right)));
    if (
      config.endpoint === preset.endpoint &&
      config.format === preset.format &&
      config.auth_header === preset.auth_header &&
      config.auth_prefix === preset.auth_prefix &&
      headers(config.headers) === headers(preset.headers)
    ) {
      return presetName;
    }
  }
  return null;
}

/** Asks the saved provider for its models, which shows that its key and address work.
 * Null where the list proves nothing: there is none, or it is open to anyone. */
export async function fetchSavedModels(config: AppConfig): Promise<string[] | null> {
  const { active, ollama, openai_compat, custom_api } = config.provider;
  if (active === "custom_api") {
    const preset = matchingCustomPreset(custom_api);
    return preset ? fetchProviderModels(active, custom_api?.endpoint ?? "", customApiPreset(preset)) : null;
  }
  if (active === "open_ai_compat" && openai_compat.base_url.includes("openrouter.ai")) return null;
  const endpoint = active === "ollama" ? ollama.endpoint : active === "open_ai_compat" ? openai_compat.base_url : "";
  return fetchProviderModels(active, endpoint);
}

/** Shared discovery and synthetic screenshot verification for provider model pickers. */
export function useProviderModelSetup(
  config: AppConfig,
  apiKey = "",
  credentialRevision = 0,
  savedCredentialRevision = 0,
) {
  const active = config.provider.active;
  const customApi = config.provider.custom_api;
  const endpoint =
    active === "ollama"
      ? config.provider.ollama.endpoint
      : active === "open_ai_compat"
        ? config.provider.openai_compat.base_url
        : active === "custom_api"
          ? customApi?.endpoint ?? ""
          : "";
  const requestApiKey = apiKey.trim().length > 0 ? apiKey : undefined;
  const customPreset =
    active === "custom_api" ? matchingCustomPreset(customApi) : null;
  const discoveryConfig = useMemo(
    () => (customPreset ? customApiPreset(customPreset) : undefined),
    [customPreset],
  );
  const availabilityKey = JSON.stringify([active, endpoint, customPreset]);
  const sourceKey = JSON.stringify([
    availabilityKey,
    credentialRevision,
    savedCredentialRevision,
  ]);
  const [readiness, setReadiness] = useState<{
    key: string;
    valid: boolean;
    credentialAvailable: boolean;
  }>({ key: "", valid: false, credentialAvailable: false });

  useEffect(() => {
    let current = true;
    setReadiness({ key: availabilityKey, valid: false, credentialAvailable: false });
    if (active === "custom_api" && !customPreset) {
      return () => {
        current = false;
      };
    }
    void modelCredentialsAvailable(active, endpoint, discoveryConfig, requestApiKey)
      .then((credentialAvailable) => {
        if (current)
          setReadiness({ key: availabilityKey, valid: true, credentialAvailable });
      })
      .catch(() => {
        if (current)
          setReadiness({ key: availabilityKey, valid: false, credentialAvailable: false });
      });
    return () => {
      current = false;
    };
  }, [
    active,
    endpoint,
    customPreset,
    discoveryConfig,
    availabilityKey,
    credentialRevision,
    requestApiKey,
    savedCredentialRevision,
  ]);

  const ready =
    readiness.key === availabilityKey &&
    readiness.valid &&
    (readiness.credentialAvailable || requestApiKey !== undefined);
  const fetchModels = (): Promise<string[]> =>
    fetchProviderModels(active, endpoint, discoveryConfig, requestApiKey);
  const verifyModel = (model: string): Promise<void> =>
    probeProviderModelVision(active, endpoint, model, discoveryConfig, requestApiKey);
  const currentModel =
    active === "ollama"
      ? config.provider.ollama.model
      : active === "anthropic"
        ? config.provider.anthropic.model
        : active === "open_ai_compat"
          ? config.provider.openai_compat.model
          : customApi?.model ?? "";
  return { active, customPreset, currentModel, ready, sourceKey, fetchModels, verifyModel };
}
