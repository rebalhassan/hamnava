import type { JSX } from "react";
import { Field, Section } from "@/components/field";
import { Textarea } from "@/components/ui/textarea";
import type { AppConfig } from "../../types/core";

interface Props {
  config: AppConfig;
  onChange: (config: AppConfig) => void;
}

/** The two user-editable parts of Hamnava's instructions. */
export function PromptSection({ config, onChange }: Props): JSX.Element {
  const prompt = (patch: Partial<NonNullable<AppConfig["prompt"]>>): void =>
    onChange({ ...config, prompt: { ...config.prompt, ...patch } });
  return (
    <Section
      id="prompt-heading"
      title="Prompt"
      description="Two parts of Hamnava's instructions are yours to edit. They shape its personality and preferences; the safety rules always come after them and cannot be changed from here. Each part is trimmed to 2000 characters."
    >
      <Field label="Soul" htmlFor="prompt-soul">
        <Textarea
          id="prompt-soul"
          rows={5}
          value={config.prompt?.soul ?? ""}
          onChange={(event) => prompt({ soul: event.target.value })}
        />
      </Field>
      <Field label="Part 2 (purpose to be decided)" htmlFor="prompt-part-two">
        <Textarea
          id="prompt-part-two"
          rows={4}
          value={config.prompt?.part_two ?? ""}
          onChange={(event) => prompt({ part_two: event.target.value })}
        />
      </Field>
    </Section>
  );
}
