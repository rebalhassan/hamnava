export interface TtsConfig { enabled: boolean; voice_id: string | null; voice_name?: string | null; disclosure_acknowledged: boolean }
export interface TtsPreferences { enabled: boolean; voiceId: string | null }
export interface VoiceChoice { voiceId: string; name: string }
export interface CatalogStatus { voices: VoiceChoice[]; hasMore: boolean; limitReached: boolean }
export type SpeechOwner = { kind: "reply"; messageId: string } | { kind: "preview" };
export type SpeechState = "idle" | "preparing" | "speaking" | "finished" | "cancelled" | "error";
export interface SpeechEvent { generation: number; owner: SpeechOwner; state: SpeechState; code?: string | null; message?: string | null }
export interface SpeechStatus { config: TtsConfig; keyPresent: boolean; keystoreAvailable: boolean; setupHint: string | null; active: SpeechEvent | null; credits: boolean }
