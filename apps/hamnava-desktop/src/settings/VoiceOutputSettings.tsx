import { useEffect, useRef, useState, type JSX } from "react";
import { ttsStatus, ttsSetKey, ttsDeleteKey, ttsAcknowledgeDisclosure, ttsSetPreferences, ttsVoicesRefresh, ttsVoicesLoadMore, ttsPreview, speechError } from "../bridge/ttsCommands";
import { onCreditsChanged } from "../bridge/accountCommands";
import type { CatalogStatus, SpeechStatus } from "../types/speech";
import { usePetSpeech } from "../pet/usePetSpeech";
import { SpeechIndicator } from "../pet/SpeechIndicator";
import { Field, Section } from "@/components/field";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
export const SPEECH_DISCLOSURE = "Hamnava sends assistant reply text to ElevenLabs to generate speech, including replies from a local LLM. Replies may contain information from your messages or screenshots. Voice generation may use your ElevenLabs credits. ElevenLabs may retain requests under your account's data policy. Microphone audio and screenshot files are not sent to ElevenLabs. Enable cloud speech?";
const emptyCatalog: CatalogStatus = { voices: [], hasMore: false, limitReached: false };
export function VoiceOutputSettings(): JSX.Element {
  const [status, setStatus] = useState<SpeechStatus | null>(null), [key, setKey] = useState(""), [catalog, setCatalog] = useState(emptyCatalog);
  const [setupPending, setSetupPending] = useState(false), [catalogPending, setCatalogPending] = useState(false), [previewPending, setPreviewPending] = useState(false), [error, setError] = useState<string | null>(null);
  const generation = useRef(0), catalogSequence = useRef(0), setupGuard = useRef(false), catalogGuard = useRef(false), previewGuard = useRef(false), mounted = useRef(true);
  const speech = usePetSpeech();
  useEffect(() => { mounted.current = true; const current = generation.current; void ttsStatus().then(value => { if (mounted.current && current === generation.current) setStatus(value); }).catch(() => { }); return () => { mounted.current = false; generation.current++; }; }, []);
  useEffect(() => {
    let active = true, unlisten: (() => void) | undefined;
    void onCreditsChanged(() => { const current = ++generation.current; void ttsStatus().then(value => { if (mounted.current && current === generation.current) setStatus(value); }).catch(() => { }); })
      .then(stop => { if (active) unlisten = stop; else stop(); }).catch(() => { });
    return () => { active = false; unlisten?.(); };
  }, []);
  async function setup(action: () => Promise<void>, account = false): Promise<void> {
    if (setupGuard.current) return; setupGuard.current = true; setSetupPending(true); setError(null); const current = ++generation.current;
    if (account) { catalogSequence.current++; catalogGuard.current = false; setCatalogPending(false); setCatalog(emptyCatalog); setStatus(old => old ? { ...old, keyPresent: false, config: { ...old.config, voice_id: null, disclosure_acknowledged: false } } : old); }
    try {
      await action();
      if (!mounted.current || generation.current !== current) return;
      const updated = await ttsStatus();
      if (mounted.current && generation.current === current) setStatus(updated);
    }
    catch (failure) { if (mounted.current && generation.current === current) { setError(speechError(failure)); try { const repaired = await ttsStatus(); if (mounted.current && generation.current === current) setStatus(repaired); } catch { } } }
    finally { if (account) setKey(""); setupGuard.current = false; if (mounted.current) setSetupPending(false); }
  }
  async function fetchVoices(more: boolean): Promise<void> {
    if (catalogGuard.current) return; catalogGuard.current = true; setCatalogPending(true); setError(null); const current = generation.current, sequence = ++catalogSequence.current;
    try { const value = await (more ? ttsVoicesLoadMore() : ttsVoicesRefresh()); if (mounted.current && current === generation.current && sequence === catalogSequence.current) setCatalog(value); }
    catch (failure) { if (mounted.current && current === generation.current && sequence === catalogSequence.current) setError(speechError(failure)); }
    finally { if (sequence === catalogSequence.current) { catalogGuard.current = false; if (mounted.current) setCatalogPending(false); } }
  }
  async function preview(): Promise<void> {
    if (previewGuard.current || speech.phase !== "idle") return; previewGuard.current = true; setPreviewPending(true); setError(null);
    const current = generation.current;
    try { const admitted = await ttsPreview(); if (current === generation.current) await speech.refresh(admitted); }
    catch (failure) { if (mounted.current && current === generation.current) setError(speechError(failure)); }
    finally { previewGuard.current = false; if (mounted.current) setPreviewPending(false); }
  }
  const config = status?.config, credits = !!status?.credits; const canFetch = !!status?.keyPresent && !!status.keystoreAvailable && !!config?.disclosure_acknowledged;
  const canPreview = (credits || (canFetch && !!config?.enabled && !!config.voice_id)) && !setupPending && !catalogPending && !previewPending && speech.phase === "idle";
  const check = "size-4 accent-foreground";
  return <Section id="speech-heading" title="Voice output" description="Spoken replies from ElevenLabs. Nothing is sent until you save a key and accept the disclosure.">
    {credits ? <Field label="Voice">
      <p className="text-[13px]">Voice: on, using starter credits</p>
    </Field> : <>
    <Field label="Automatic speech">
      <label className="flex items-center gap-2 text-[13px]"><input type="checkbox" className={check} checked={config?.enabled ?? true} disabled={!status || setupPending} onChange={event => void setup(() => ttsSetPreferences({ enabled: event.target.checked, voiceId: config?.voice_id ?? null }))} /> Automatic speech</label>
    </Field>
    <Field label="ElevenLabs API key" htmlFor="tts-key" guide="speech-key" hint={status?.setupHint}>
      <Input id="tts-key" type="password" autoComplete="off" value={key} onChange={event => setKey(event.target.value)} placeholder={status?.keyPresent ? "Key stored — never displayed" : "Enter a key"} />
      <div className="flex gap-2">
        <Button type="button" variant="outline" size="sm" disabled={!key.trim() || setupPending || !status?.keystoreAvailable} onClick={() => void setup(() => ttsSetKey(key), true)}>Save key</Button>
        <Button type="button" variant="ghost" size="sm" disabled={!status?.keyPresent || setupPending} onClick={() => void setup(ttsDeleteKey, true)}>Delete key</Button>
      </div>
    </Field>
    <Field label="Cloud speech consent" guide={status?.keyPresent && !config?.disclosure_acknowledged ? "speech-consent" : undefined} hint={SPEECH_DISCLOSURE}>
      <label className="flex items-center gap-2 text-[13px]"><input type="checkbox" className={check} checked={config?.disclosure_acknowledged ?? false} disabled={!status?.keyPresent || setupPending} onChange={event => void setup(() => ttsAcknowledgeDisclosure(event.target.checked))} /> Enable cloud speech</label>
    </Field>
    <Field label="Voice" htmlFor="tts-voice" guide={canFetch && !config?.voice_id ? "speech-voice" : undefined} hint={catalog.limitReached ? "Voice list limit reached. Refresh to start a new bounded list." : undefined}>
      <NativeSelect id="tts-voice" value={config?.voice_id ?? ""} disabled={!canFetch || setupPending} onChange={event => void setup(() => ttsSetPreferences({ enabled: config?.enabled ?? true, voiceId: event.target.value || null }))}>
        <option value="">Choose a voice</option>{config?.voice_id && !catalog.voices.some(voice => voice.voiceId === config.voice_id) && <option value={config.voice_id}>{config.voice_name || "Selected voice"}</option>}{catalog.voices.map(voice => <option key={voice.voiceId} value={voice.voiceId}>{voice.name}</option>)}
      </NativeSelect>
      <div className="flex gap-2">
        <Button type="button" variant="outline" size="sm" disabled={!canFetch || setupPending || catalogPending} onClick={() => void fetchVoices(false)}>Refresh voices</Button>
        <Button type="button" variant="outline" size="sm" disabled={!canFetch || !catalog.hasMore || setupPending || catalogPending} onClick={() => void fetchVoices(true)}>Load more</Button>
      </div>
    </Field>
    </>}
    <Field label="Preview" hint="Preview and future replies may use credits. Retention follows your ElevenLabs account policy; stopping cannot recall server processing or buffered device audio. Voice input remains local." className="border-b-0">
      <div className="flex gap-2">
        <Button type="button" variant="outline" size="sm" data-guide={credits || (canFetch && config?.enabled && config.voice_id) ? "speech-ready" : undefined} disabled={!canPreview} onClick={() => void preview()}>Preview</Button>
        {previewPending && speech.phase === "idle" && <Button type="button" variant="ghost" size="sm" onClick={() => void speech.stop()}>Stop speech</Button>}
      </div>
      <SpeechIndicator phase={speech.phase} onStop={() => void speech.stop()} />
      {(error || speech.error) && <p className="text-xs text-destructive" role="alert">{error || speech.error}</p>}
    </Field>
  </Section>;
}
