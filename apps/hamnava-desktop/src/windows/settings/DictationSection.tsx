import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { HotkeyRecorder } from "../../settings/HotkeyRecorder";

type Readiness = "unsupported" | "runtime_unavailable" | "missing" | "off" | "on" | "shortcut_unavailable";

const errorText = (error: unknown, fallback: string): string =>
  typeof error === "string" ? error : fallback;

function statusText(ready: Readiness | null, hotkey: string): string {
  switch (ready) {
    case null: return "Checking…";
    case "unsupported": return "Dictation is only available on Windows.";
    case "runtime_unavailable": return "This build does not include the local dictation runtime.";
    case "missing": return "Download the Cohere Transcribe 2 Nano model (about 386 MB) first.";
    case "shortcut_unavailable": return `${hotkey} is already in use. Pick another shortcut below, or free it and enable dictation again.`;
    case "on": return `On. Hold ${hotkey}, speak, then let go. It never presses Enter or sends.`;
    case "off": return "Off.";
  }
}

/** Dictation into other apps. Every control applies at once, unlike the rest of Settings. */
export function DictationSection(): JSX.Element {
  const [ready, setReady] = useState<Readiness | null>(null);
  const [hotkey, setHotkey] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    void Promise.all([
      invoke<Readiness>("dictation_readiness"),
      invoke<string>("dictation_hotkey").catch(() => null),
    ]).then(([status, saved]) => {
      if (!current) return;
      setReady(status);
      setHotkey(saved);
    }).catch(() => {
      if (current) setError("Couldn't check local dictation setup.");
    });
    return () => { current = false; };
  }, []);

  const update = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      setReady(ready === "missing"
        ? await invoke<Readiness>("dictation_install")
        : await invoke<Readiness>("dictation_set_enabled", { enabled: ready !== "on" }));
    } catch (err) {
      setError(errorText(err, "Couldn't update local dictation."));
    } finally {
      setBusy(false);
    }
  };

  const usable = ready !== null && ready !== "unsupported" && ready !== "runtime_unavailable";
  const installed = usable && ready !== "missing";
  return (
    <Section
      id="dictation-heading"
      title="Dictation"
      description="Hold a shortcut and talk to type into any app. Speech is turned into text on this device. Changes on this page apply right away."
    >
      <Field label="Dictation" hint={statusText(ready, hotkey ?? "the shortcut")}>
        {usable && (
          <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => void update()}>
            {busy ? (ready === "missing" ? "Downloading dictation model…" : "Updating dictation…")
              : ready === "missing" ? "Download dictation model"
              : ready === "on" ? "Disable dictation" : "Enable dictation"}
          </Button>
        )}
        {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
      </Field>
      {usable && hotkey !== null && (
        <HotkeyField hotkey={hotkey} onSaved={(saved, status) => { setHotkey(saved); setReady(status); }} />
      )}
      {installed && <LanguageField />}
      {installed && <PolishField />}
    </Section>
  );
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

function LanguageField(): JSX.Element {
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
      hint="The language you speak. Automatic detection is less accurate under about 4 seconds, and only knows the languages listed here."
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

interface HotkeyProps {
  hotkey: string;
  onSaved: (hotkey: string, ready: Readiness) => void;
}

function HotkeyField({ hotkey, onSaved }: HotkeyProps): JSX.Element {
  const [error, setError] = useState<string | null>(null);
  const change = async (next: string): Promise<void> => {
    setError(null);
    try {
      const saved = await invoke<string>("dictation_set_hotkey", { hotkey: next });
      onSaved(saved, await invoke<Readiness>("dictation_readiness"));
    } catch (err) {
      setError(errorText(err, "Couldn't change the dictation shortcut."));
    }
  };
  return (
    <Field
      label="Shortcut"
      hint="Click, then press the new combination. Esc cancels. Hold it to dictate; let go to type."
    >
      <HotkeyRecorder value={hotkey} onChange={(next) => void change(next)} />
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </Field>
  );
}

function PolishField(): JSX.Element {
  const [polish, setPolish] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    void invoke<boolean>("dictation_polish").then((value) => {
      if (current) setPolish(value);
    }).catch(() => {
      if (current) setError("Couldn't read the dictation cleanup setting.");
    });
    return () => { current = false; };
  }, []);
  const toggle = async (enabled: boolean): Promise<void> => {
    setError(null);
    try {
      setPolish(await invoke<boolean>("dictation_set_polish", { enabled }));
    } catch (err) {
      setError(typeof err === "string" ? err : "Couldn't save the dictation cleanup setting.");
    }
  };
  return (
    <Field
      label="AI cleanup"
      htmlFor="dictation-polish"
      hint="Your AI provider rewrites each dictation for the field you're typing in (line breaks, lists, Markdown) and the text streams in as it's written. The transcript and the app's name are sent to that provider; nothing is sent if its cloud disclosure isn't accepted."
    >
      <div className="flex items-center gap-3">
        <Switch
          id="dictation-polish"
          checked={polish === true}
          disabled={polish === null}
          onCheckedChange={(enabled) => void toggle(enabled)}
        />
        <label htmlFor="dictation-polish" className="text-[13px]">
          Clean up dictation with AI
        </label>
      </div>
      {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
    </Field>
  );
}
