import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CatalogStatus, SpeechEvent, SpeechStatus, TtsPreferences } from "../types/speech";
export async function ttsNewPromptAttempt(): Promise<void> { return invoke("tts_new_prompt_attempt"); }
export async function ttsStatus(): Promise<SpeechStatus> { return invoke("tts_status"); }
export async function ttsSetKey(key: string): Promise<void> { return invoke("tts_set_key", { key }); }
export async function ttsDeleteKey(): Promise<void> { return invoke("tts_delete_key"); }
export async function ttsAcknowledgeDisclosure(acknowledged: boolean): Promise<void> { return invoke("tts_acknowledge_disclosure", { acknowledged }); }
export async function ttsSetPreferences(preferences: TtsPreferences): Promise<void> { return invoke("tts_set_preferences", { preferences }); }
export async function ttsVoicesRefresh(): Promise<CatalogStatus> { return invoke("tts_voices_refresh"); }
export async function ttsVoicesLoadMore(): Promise<CatalogStatus> { return invoke("tts_voices_load_more"); }
export async function ttsPreview(): Promise<number> { return invoke("tts_preview"); }
export async function ttsStop(): Promise<void> { return invoke("tts_stop"); }
export async function onSpeechEvent(callback: (event: SpeechEvent) => void): Promise<UnlistenFn> { return listen<SpeechEvent>("speech-event", event => callback(event.payload)); }
/** Only stable codes influence copy; arbitrary error bodies/messages are never rendered. */
export function speechError(error: unknown): string {
  const code = error && typeof error === "object" && "code" in error ? String(error.code) : "";
  const messages: Record<string, string> = {
    auth: "ElevenLabs rejected speech authorization. Check your API key or account policy.", permission: "Check your ElevenLabs account permissions in Settings.",
    account_restricted: "ElevenLabs blocked speech under its account or abuse policy. Check your ElevenLabs account policy.",
    plan_required: "ElevenLabs requires a paid plan for this speech request. Check your account and selected voice.",
    unavailable: "The speech voice or model is unavailable. Check voice setup in Settings.", rate_limited: "Check your ElevenLabs credits or rate limit. No automatic retry was made.",
    rejected: "ElevenLabs rejected the speech request. Check voice setup in Settings.", device: "Speech output is unavailable. Check your default audio device.",
    too_long: "This reply is too long to speak. You can still read it.", keystore_unavailable: "The platform keystore is unavailable. Text chat is still available.",
    missing_key: "Add an ElevenLabs API key in Settings.", disclosure_required: "Confirm the ElevenLabs disclosure in Settings.", invalid_voice: "Choose a valid voice in Settings.",
    timeout: "Speech timed out. You can still read the reply.", network: "Speech could not connect. You can still read the reply.",
    malformed_audio: "Speech returned invalid audio. You can still read the reply.", busy: "Speech is busy. Stop the current operation and try again.", cancelled: "Speech stopped.",
    limit: "Speech reached a safety limit. You can still read the reply.", worker: "The speech worker stopped. You can still read the reply.",
  };
  return messages[code] ?? "Couldn't update voice output. Check setup and try again.";
}
