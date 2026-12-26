import type { JSX } from "react";
import { Field } from "@/components/field";
import type { AnthropicConfig, OpenAiCompatConfig } from "../../types/core";

interface Level<T> {
  value: T;
  label: string;
  /** What choosing it means, shown while it is selected. */
  note: string;
}

/** Anthropic's effort levels. Its newest models always think, so there is no "off". */
export const ANTHROPIC_LEVELS: Level<AnthropicConfig["effort"]>[] = [
  { value: "low", label: "Low", note: "Quickest replies. Good for everyday tasks." },
  { value: "medium", label: "Medium", note: "A little more care, a little slower." },
  { value: "high", label: "High", note: "Works through harder problems. Noticeably slower." },
  { value: "x_high", label: "Extra", note: "For long, difficult work. Slow, and costs more." },
  { value: "max", label: "Max", note: "Thinks as long as it needs. The slowest and most expensive." },
];

export const COMPAT_LEVELS: Level<NonNullable<OpenAiCompatConfig["effort"]> | null>[] = [
  { value: null, label: "Auto", note: "Hamnava and the model decide." },
  { value: "off", label: "Off", note: "Answers straight away, if the model allows it." },
  { value: "low", label: "Low", note: "Thinks briefly. Good for everyday tasks." },
  { value: "medium", label: "Medium", note: "A little more care, a little slower." },
  { value: "high", label: "High", note: "Works through harder problems. Noticeably slower." },
];

interface Props<T> {
  levels: Level<T>[];
  value: T;
  onChange: (value: T) => void;
}

/** One row of levels, with a line explaining only the selected one. */
export function ThinkingLevel<T extends string | null>({ levels, value, onChange }: Props<T>): JSX.Element {
  return (
    <Field
      label="Thinking"
      description="How long the model thinks before it replies."
      hint={levels.find((level) => level.value === value)?.note}
    >
      <div role="radiogroup" aria-label="Thinking" className="grid auto-cols-fr grid-flow-col rounded-md bg-muted p-1">
        {/* `relative` holds the hidden input in place: without it, focusing one scrolls the whole window. */}
        {levels.map((level) => (
          <label
            key={level.label}
            className="relative cursor-pointer rounded-sm px-1 py-1.5 text-center text-[13px] text-muted-foreground transition-colors duration-200 hover:text-foreground has-checked:bg-linear-to-b has-checked:from-accent has-checked:to-[#D9F4CD] has-checked:font-bold has-checked:text-foreground has-checked:shadow-[inset_0_0_0_1px_#9ADD83] has-focus-visible:ring-2 has-focus-visible:ring-ring has-disabled:cursor-not-allowed has-disabled:opacity-50"
          >
            <input
              type="radio"
              name="thinking-level"
              className="sr-only"
              checked={level.value === value}
              onChange={() => onChange(level.value)}
            />
            {level.label}
          </label>
        ))}
      </div>
    </Field>
  );
}
