import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type JSX } from "react";
import { Field } from "@/components/field";
import { NativeSelect } from "@/components/ui/native-select";

const DEFAULT_HINT =
  "The language you speak. Automatic detection is less accurate under about 4 seconds, and only knows the languages listed here.";

/** What a rejected command says, or `fallback`. */
export function errorText(error: unknown, fallback: string): string {
  if (typeof error === "string") return error;
  const message = (error as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message : fallback;
}

/** What the Cohere model was trained on; Rust rejects anything else. */
const LANGUAGES = [
  ["en", "English"],
  ["ar", "Arabic"],
  ["zh", "Chinese (Mandarin)"],
  ["nl", "Dutch"],
  ["fr", "French"],
  ["de", "German"],
  ["el", "Greek"],
  ["it", "Italian"],
  ["ja", "Japanese"],
  ["ko", "Korean"],
  ["pl", "Polish"],
  ["pt", "Portuguese"],
  ["es", "Spanish"],
  ["vi", "Vietnamese"],
  ["auto", "Detect automatically"],
] as const;

/** The language spoken to Transcribe 2 Nano, for dictation and voice input. Saved at once. */
export function LanguageField({ hint }: { hint?: string }): JSX.Element {
  const [language, setLanguage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    void invoke<string>("dictation_language").then((saved) => {
      if (current) setLanguage(saved);
    }).catch(() => {
      if (current) setError("Couldn't read the dictation language.");
    });
    return () => { current = false; };
  }, []);
  const change = async (next: string): Promise<void> => {
    setError(null);
    try {
      setLanguage(await invoke<string>("dictation_set_language", { language: next }));
    } catch (err) {
      setError(errorText(err, "Couldn't save the dictation language."));
    }
  };
  return (
    <Field
      label="Language"
      htmlFor="dictation-language"
      hint={hint ?? DEFAULT_HINT}
    >
      <NativeSelect
        id="dictation-language"
        value={language ?? "en"}
        disabled={language === null}
        onChange={(event) => void change(event.target.value)}
      >
        {LANGUAGES.map(([code, name]) => <option key={code} value={code}>{name}</option>)}
      </NativeSelect>
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </Field>
  );
}
