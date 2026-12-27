import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState, type JSX } from "react";
import { Field, Section } from "@/components/field";
import { ModelDownload } from "@/components/ModelDownload";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import {
  downloadEnded,
  voiceModelDownload,
  voiceModelDownloadCancel,
  voiceStatus,
  type ModelProgress,
  type ModelStatus,
} from "../../bridge/coreCommands";
import { HotkeyRecorder } from "../../settings/HotkeyRecorder";

type Readiness = "unsupported" | "runtime_unavailable" | "missing" | "off" | "on" | "shortcut_unavailable";

function errorText(error: unknown, fallback: string): string {
  if (typeof error === "string") return error;
  const message = (error as { message?: unknown } | null)?.message;
  return typeof message === "string" ? message : fallback;
}

function statusText(ready: Readiness | null, hotkey: string): string {
  switch (ready) {
    case null: return "Checking…";
    case "unsupported": return "Dictation is only available on Windows.";
    case "runtime_unavailable": return "This build does not include the local dictation runtime.";
    case "missing": return "Download the Transcribe 2 Nano model first. Voice input uses it too.";
    case "shortcut_unavailable": return `${hotkey} is already in use. Pick another shortcut below, or free it and enable dictation again.`;
    case "on": return `On. Hold ${hotkey}, speak, then let go. It never presses Enter or sends.`;
    case "off": return "Off.";
  }
}

/** Dictation into other apps. Every control applies at once, unlike the rest of Settings. */
export function DictationSection(): JSX.Element {
  const [ready, setReady] = useState<Readiness | null>(null);
  const [hotkey, setHotkey] = useState<string | null>(null);
  const [model, setModel] = useState<ModelStatus | null>(null);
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

  const refreshModel = useCallback(async (): Promise<void> => {
    setModel((await voiceStatus()).nano);
  }, []);

  // The download belongs to the app, not this page: pick up one that is already running.
  useEffect(() => {
    let current = true;
    let unlisten: (() => void) | undefined;
    const failed = (): void => {
      if (current) setError("Couldn't check the voice model.");
    };
    void listen<ModelProgress>("voice-model-progress", ({ payload }) => {
      if (!current || payload.model !== "cohere_nano") return;
      if (!downloadEnded(payload)) {
        setModel((known) => known && { ...known, downloading: true, progress: payload.progress, error: null });
        return;
      }
      void Promise.all([refreshModel(), invoke<Readiness>("dictation_readiness").then(setReady)]).catch(failed);
    }).then((stop) => {
      if (current) unlisten = stop;
      else stop();
    });
    refreshModel().catch(failed);
    return () => { current = false; unlisten?.(); };
  }, [refreshModel]);

  const run = async (change: () => Promise<void>, fallback: string): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      await change();
    } catch (err) {
      setError(errorText(err, fallback));
    } finally {
      setBusy(false);
    }
  };
  const toggle = (): Promise<void> => run(
    async () => setReady(await invoke<Readiness>("dictation_set_enabled", { enabled: ready !== "on" })),
    "Couldn't update local dictation.",
  );
  const download = (cancel: boolean): Promise<void> => run(async () => {
    await (cancel ? voiceModelDownloadCancel() : voiceModelDownload("cohere_nano"));
    await refreshModel();
  }, "Couldn't update the voice model. Please retry.");

  const usable = ready !== null && ready !== "unsupported" && ready !== "runtime_unavailable";
  const installed = usable && ready !== "missing";
  return (
    <Section
      id="dictation-heading"
      title="Dictation"
      description="Hold a shortcut and talk to type into any app. Speech is turned into text on this device. Changes on this page apply right away."
    >
      <Field label="Dictation" hint={statusText(ready, hotkey ?? "the shortcut")}>
        {ready === "missing" && model && (
          <ModelDownload
            size="386 MB"
            status={model}
            disabled={busy}
            onStart={() => void download(false)}
            onCancel={() => void download(true)}
          />
        )}
        {installed && (
          <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => void toggle()}>
            {busy ? "Updating dictation…" : ready === "on" ? "Disable dictation" : "Enable dictation"}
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
