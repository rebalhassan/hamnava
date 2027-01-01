import { useEffect, useRef, useState, type JSX } from "react";
import { Field } from "@/components/field";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";

interface Props {
  id?: string;
  label?: string;
  value: string;
  ready: boolean;
  sourceKey: string;
  onFetch: () => Promise<string[]>;
  onVerify: (model: string) => Promise<void>;
  onSelect: (model: string) => void;
}

interface RequestState {
  sourceKey: string;
  models: string[];
  loading: boolean;
  error: string | null;
}

interface VerificationState {
  sourceKey: string;
  model: string;
  status: "checking" | "verified" | "unsupported" | "error";
  error?: string;
}

function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error === null || typeof error !== "object") return "";
  if ("message" in error && typeof error.message === "string") return error.message;
  return Object.values(error).find((value): value is string => typeof value === "string") ?? "";
}

/** Native model picker that verifies screenshot support before committing a choice. */
export function ModelSelector({
  id = "provider-model",
  label = "Model",
  value,
  ready,
  sourceKey,
  onFetch,
  onVerify,
  onSelect,
}: Props): JSX.Element {
  const [request, setRequest] = useState<RequestState | null>(null);
  const [verification, setVerification] = useState<VerificationState | null>(null);
  // Verification may finish after other settings edits. Commit through the
  // latest callback so a pending probe cannot overwrite those newer edits.
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;
  const generation = useRef(0);
  const activeSourceKey = useRef(sourceKey);
  activeSourceKey.current = sourceKey;
  const current = request?.sourceKey === sourceKey ? request : null;
  const currentVerification =
    verification?.sourceKey === sourceKey ? verification : null;
  const models = current?.models ?? [];
  const loading = current?.loading ?? false;
  const error = current?.error ?? null;
  const checking = currentVerification?.status === "checking";

  useEffect(() => {
    generation.current += 1;
    setRequest({ sourceKey, models: [], loading: false, error: null });
    setVerification(null);
    return () => {
      generation.current += 1;
    };
  }, [sourceKey]);

  const fetchModels = async (): Promise<void> => {
    const requestGeneration = ++generation.current;
    setVerification(null);
    setRequest({ sourceKey, models: [], loading: true, error: null });
    try {
      const fetched = await onFetch();
      if (
        generation.current !== requestGeneration ||
        activeSourceKey.current !== sourceKey
      )
        return;
      setRequest({
        sourceKey,
        models: [...new Set(fetched)].sort(),
        loading: false,
        error: null,
      });
    } catch {
      if (
        generation.current !== requestGeneration ||
        activeSourceKey.current !== sourceKey
      )
        return;
      setRequest({
        sourceKey,
        models: [],
        loading: false,
        error: "Couldn't fetch models. Check the provider settings and try again.",
      });
    }
  };

  const verifyModel = async (model: string): Promise<void> => {
    if (!ready || !models.includes(model)) return;
    const requestGeneration = ++generation.current;
    setVerification({ sourceKey, model, status: "checking" });
    try {
      await onVerify(model);
      if (
        generation.current !== requestGeneration ||
        activeSourceKey.current !== sourceKey
      )
        return;
      setVerification({ sourceKey, model, status: "verified" });
      onSelectRef.current(model);
    } catch (error) {
      if (
        generation.current !== requestGeneration ||
        activeSourceKey.current !== sourceKey
      )
        return;
      // Native IPC supplies curated messages, never raw provider response bodies.
      const message = errorMessage(error);
      const unsupported = /does not support image input/i.test(message);
      setVerification({
        sourceKey,
        model,
        status: unsupported ? "unsupported" : "error",
        error: message,
      });
    }
  };

  // The saved model shows until another is verified, so the choice survives a save or reopen.
  const saved = value.trim();
  const selectedModel =
    currentVerification?.status === "checking" ||
    currentVerification?.status === "verified"
      ? currentVerification.model
      : saved;

  return (
    <Field
      label={label}
      htmlFor={id}
      guide={id}
      hint={
        !ready
          ? "Set up the provider and credentials before fetching models."
          : models.length === 0 && !error
            ? saved
              ? "Fetch models to choose a different one."
              : "Fetch models to choose one from this provider."
            : undefined
      }
    >
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <NativeSelect
            id={id}
            value={selectedModel}
            disabled={!ready || loading || checking || models.length === 0}
            onChange={(event) => {
              if (event.target.value) void verifyModel(event.target.value);
            }}
          >
            <option value="" disabled>
              {models.length > 0 ? "Choose a model" : "Fetch models first"}
            </option>
            {selectedModel && !models.includes(selectedModel) && (
              <option value={selectedModel}>{selectedModel}</option>
            )}
            {models.map((model) => (
              <option key={model} value={model}>
                {model}
              </option>
            ))}
          </NativeSelect>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!ready || loading || checking}
          onClick={() => void fetchModels()}
        >
          {loading ? "Fetching…" : "Fetch models"}
        </Button>
      </div>
      <p className="text-xs leading-5 text-muted-foreground">
        Checking sends a synthetic 32×32 image and a short instruction. Output
        starts at 256 tokens and may increase to 1,024, with up to four requests
        for compatibility retries. Your provider may charge for image input,
        output, and any reasoning tokens used.
      </p>
      {currentVerification?.status === "checking" && (
        <p role="status" aria-live="polite" className="text-xs leading-5 text-muted-foreground">
          Checking screenshot support…
        </p>
      )}
      {currentVerification?.status === "verified" && (
        <p role="status" aria-live="polite" className="text-xs leading-5 text-muted-foreground">
          Screenshot support verified.
        </p>
      )}
      {currentVerification?.status === "unsupported" && (
        <p role="alert" className="text-xs leading-5 text-destructive">
          This model does not support image input. Choose another model.
        </p>
      )}
      {currentVerification?.status === "error" && (
        <p role="alert" className="text-xs leading-5 text-destructive">
          Couldn’t verify screenshot support. {currentVerification.error || "Try again."} The model has not been selected.
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs leading-5 text-destructive">
          {error}
        </p>
      )}
    </Field>
  );
}
