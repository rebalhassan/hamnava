import { invoke } from "@tauri-apps/api/core";
import type { CustomApiConfig } from "../types/customApi";
import type { ProviderId } from "../types/core";

/** Checks provider readiness without returning a saved API credential. */
export const modelCredentialsAvailable = (
  provider: ProviderId,
  endpoint: string,
  customApi?: CustomApiConfig,
  apiKey?: string,
): Promise<boolean> =>
  invoke<boolean>("model_credentials_available", {
    provider,
    endpoint,
    ...(customApi === undefined ? {} : { customApi }),
    ...(apiKey === undefined ? {} : { apiKey }),
  });

/** Lists provider model IDs; a typed key is request-scoped and never saved. */
export const fetchProviderModels = (
  provider: ProviderId,
  endpoint: string,
  customApi?: CustomApiConfig,
  apiKey?: string,
): Promise<string[]> =>
  invoke<string[]>("fetch_provider_models", {
    provider,
    endpoint,
    ...(customApi === undefined ? {} : { customApi }),
    ...(apiKey === undefined ? {} : { apiKey }),
  });

/** Verifies image support using only a synthetic image and a request-scoped key. */
export const probeProviderModelVision = (
  provider: ProviderId,
  endpoint: string,
  model: string,
  customApi?: CustomApiConfig,
  apiKey?: string,
): Promise<void> =>
  invoke<void>("probe_provider_model_vision", {
    provider,
    endpoint,
    model,
    ...(customApi === undefined ? {} : { customApi }),
    ...(apiKey === undefined ? {} : { apiKey }),
  });
