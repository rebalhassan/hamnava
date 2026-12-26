import { useState } from "react";
import { Button } from "@/components/ui/button";
import type { AppConfig } from "../../types/core";
import { ModelSelector } from "./ModelSelector";
import { useProviderModelSetup } from "./useProviderModelSetup";

export interface ModelCredentials {
  apiKey?: string;
  credentialRevision?: number;
  savedCredentialRevision?: number;
}

interface Props extends ModelCredentials {
  config: AppConfig;
  onChange: (next: AppConfig) => void;
}

/** Optional visual locator model on the active provider, verified before selection. */
export function FindOnScreenModel({
  config, onChange, apiKey, credentialRevision, savedCredentialRevision,
}: Props) {
  const { active, customPreset, currentModel, ready, sourceKey, fetchModels, verifyModel } =
    useProviderModelSetup(config, apiKey, credentialRevision, savedCredentialRevision);
  const [resetRevision, setResetRevision] = useState(0);
  const model = config.provider.find_on_screen_models?.[active] ?? "";
  const select = (value: string): void => onChange({
    ...config,
    provider: {
      ...config.provider,
      find_on_screen_models: { ...config.provider.find_on_screen_models, [active]: value },
    },
  });
  return (
    <div className="mt-3">
      <p className="mb-3 text-xs text-muted-foreground">
        Use a cheaper vision model for finding things. Uses the active provider’s endpoint and credentials.
        Currently using {model || currentModel}{model ? "." : " (main model)."}
      </p>
      {(active !== "custom_api" || customPreset) ? (
        <ModelSelector
          id="find-on-screen-model"
          label="Find-on-screen model"
          value={model || currentModel}
          ready={ready}
          sourceKey={JSON.stringify([sourceKey, resetRevision])}
          onFetch={fetchModels}
          onVerify={verifyModel}
          onSelect={select}
        />
      ) : (
        <p className="text-xs text-muted-foreground">
          Model discovery is available for supported provider presets. The main model is used unless an override is configured.
        </p>
      )}
      {model && (
        <Button type="button" variant="ghost" size="sm" onClick={() => {
          setResetRevision((revision) => revision + 1);
          select("");
        }}>
          Use main model
        </Button>
      )}
    </div>
  );
}
