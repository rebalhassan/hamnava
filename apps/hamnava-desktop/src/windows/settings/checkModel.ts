import type { AppConfig, ProviderId } from "../../types/core";
import type { ModelCheck } from "./Guide";
import { fetchSavedModels } from "./useProviderModelSetup";

const NAMES: Record<ProviderId, string> = {
  ollama: "Ollama",
  anthropic: "Anthropic",
  open_ai_compat: "your provider",
  custom_api: "your provider",
  credits: "your provider",
};
const bare = (model: string): string => model.replace(/:latest$/, "");

/** Whether the saved provider answers, and has the model, in the pet's words. */
export async function checkModel(config: AppConfig): Promise<ModelCheck> {
  const local = config.provider.active === "ollama";
  let models: string[] | null;
  try {
    models = await fetchSavedModels(config);
  } catch {
    const name = NAMES[config.provider.active];
    return local
      ? { state: "failed", line: "I couldn't reach Ollama.", fix: "Open Ollama, then save again." }
      : { state: "failed", line: `That didn't work with ${name}.`, fix: "Check the key and your connection, then save again." };
  }
  if (models === null) return { state: "unchecked" };
  if (!local) return { state: "works" };
  if (models.length === 0)
    return { state: "failed", line: "Ollama has no models yet.", fix: "Pull one that accepts images, then fetch models and save." };
  const model = config.provider.ollama.model;
  if (!models.some((each) => bare(each) === bare(model)))
    return {
      state: "failed",
      line: model ? `Ollama doesn't have ${model}.` : "No model is chosen yet.",
      fix: "Fetch models below, choose one it has, then save.",
    };
  return { state: "works" };
}
