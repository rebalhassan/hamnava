import { invoke } from "@tauri-apps/api/core";
import type { TabRect } from "../agents/tabHits";
import type {
  AppConfig,
  ConfirmDecision,
  MemoryNode,
  ProviderId,
  ModelId,
  VoiceConfig,
} from "../types/core";

export const submitPrompt = (
  text: string,
  attachScreen: boolean,
  agentMode: boolean,
  attachSnip = false,
  expectedProvider: ProviderId | null = null,
  expectedEndpoint?: string,
  circledWorkers = false,
) =>
  invoke<void>("submit_prompt", {
    text,
    attachScreen,
    agentMode,
    attachSnip,
    expectedProvider,
    ...(expectedEndpoint === undefined ? {} : { expectedEndpoint }),
    ...(circledWorkers ? { circledWorkers } : {}),
  });

export const abortSession = () => invoke<void>("abort");

export const stopWorker = (id: import("../types/core").WorkerId) => invoke<void>("stop_worker", { id });
export const stopAllWorkers = () => invoke<void>("stop_all_workers");
export const dismissWorker = (id: import("../types/core").WorkerId) => invoke<void>("dismiss_worker", { id });
/** The current roster, for a window that opens after workers started. */
export const workersSnapshot = () => invoke<import("../types/core").WorkerInfo[]>("workers_snapshot");
/** Lets the tabs window take the pointer (over a tab or card) or pass it through. */
export const agentsSetInteractive = (interactive: boolean) => invoke<void>("agents_set_interactive", { interactive });
/** Tells Rust the tabs window has nothing to show, so it hides. */
export const agentsRosterEmpty = () => invoke<void>("agents_roster_empty");
/** Where each worker tab sits, so circling one selects its worker. */
export const agentsTabRects = (rects: TabRect[]) => invoke<void>("agents_tab_rects", { rects });
/** While the user dictates or reviews a prompt, workers' reports wait. */
export const userComposing = (composing: boolean) => invoke<void>("user_composing", { composing });

export interface McpProbeTool { name: string; description: string; usable: boolean }
export const mcpProbeTools = (server: import("../types/core").McpServerConfig) => invoke<McpProbeTool[]>("mcp_probe_tools", { server });
export const mcpInstallPreset = (preset: string) => invoke<{ command: string; entry: string }>("mcp_install_preset", { preset });
export const mcpSetEnv = (server: string, values: Record<string,string>) => invoke<void>("mcp_set_env", { server, values });
export const mcpEnvKeys = (server: string) => invoke<string[]>("mcp_env_keys", { server });
export const mcpImportJson = (text: string, existingNames: string[]) => invoke<import("../types/core").McpServerConfig[]>("mcp_import_json", { text, existingNames });
/** The folders Hamnava may work in, as saved. */
export const filesGranted = () => invoke<string[]>("files_granted");
/** Opens the system folder picker; null when cancelled. */
export const filesPickFolder = () => invoke<string | null>("files_pick_folder");
/** Grants a folder; rejects with a sentence when it cannot be granted. */
export const filesGrant = (path: string) => invoke<string[]>("files_grant", { path });
export const filesRevoke = (path: string) => invoke<string[]>("files_revoke", { path });
/** Whether a Tavily key is saved; the key itself never comes back. */
export const searchKeyStatus = () => invoke<boolean>("search_key_status");
export const searchKeySet = (key: string) => invoke<void>("search_key_set", { key });
export const searchKeyClear = () => invoke<void>("search_key_clear");

export const answerQuestion = (actionId: string, answer: string) =>
  invoke<void>("answer_question", { actionId, answer });

export const confirmAction = (actionId: string, decision: ConfirmDecision, alwaysAllow = false) =>
  invoke<void>("confirm_action", { actionId, decision, alwaysAllow });

export const closePanel = () => invoke<void>("close_panel");

export const openSettings = () => invoke<void>("open_settings");

export const openInspector = () => invoke<void>("open_inspector");

/** Opens a provider sign-up or docs page; the Rust side holds the only allowed addresses. */
export const openHelpLink = (link: string) => invoke<void>("open_help_link", { link });

/** One app on the Connectors page. */
export interface ConnectorCard { id: string; name: string; connected: boolean; needs_sign_in: boolean; connecting: boolean; always_allowed: number }
/** What a connector command rejects with. */
export type ConnectFailure =
  | "not_reachable" | "cancelled" | "denied" | "timed_out" | "offline"
  | "unsupported" | "not_saved" | "busy" | "forbidden";
export const connectorsList = () => invoke<ConnectorCard[]>("connectors_list");
/** Connects one app; opens the browser if it needs a sign-in. Saved at once. */
export const connectorConnect = (id: string) => invoke<void>("connector_connect", { id });
export const connectorCancel = () => invoke<void>("connector_cancel");
export const connectorDisconnect = (id: string) => invoke<void>("connector_disconnect", { id });
export const connectorResetPermissions = (id: string) => invoke<void>("connector_reset_permissions", { id });

export const getConfig = () => invoke<AppConfig>("config_get");

export const setConfig = (config: AppConfig) =>
  invoke<void>("config_set", { config });

export const setApiKey = (provider: string, key: string, endpoint?: string) =>
  invoke<void>("set_api_key", { provider, key, ...(endpoint === undefined ? {} : { endpoint }) });

export const probeCapabilities = () => invoke<void>("probe_capabilities");

export const memoryList = () => invoke<MemoryNode[]>("memory_list");

export const memorySearch = (query: string) =>
  invoke<MemoryNode[]>("memory_search", { query });

export const memoryDelete = (nodeId: string) =>
  invoke<void>("memory_delete", { nodeId });

export const setProvider = (id: ProviderId) =>
  invoke<void>("set_provider", { id });

export const disclosureStatus = (provider: ProviderId, endpoint?: string) =>
  invoke<boolean>("disclosure_status", { provider, ...(endpoint === undefined ? {} : { endpoint }) });

export const acknowledgeDisclosure = (provider: ProviderId, endpoint?: string) =>
  invoke<void>("acknowledge_disclosure", { provider, ...(endpoint === undefined ? {} : { endpoint }) });

export const renderMarkdown = (text: string) =>
  invoke<string>("render_markdown", { text });

export const petUsesLayerShell = () => invoke<boolean>("pet_uses_layer_shell");

export const petDragStart = () => invoke<void>("pet_drag_start");

export const quitApp = () => invoke<void>("quit_app");

export const petDragDelta = (dx: number, dy: number) =>
  invoke<[number, number]>("pet_drag_delta", { dx, dy });

export const petLayout = (
  width: number,
  above: number,
  below: number,
  typing: boolean,
) => invoke<void>("pet_layout", { request: { width, above, below, typing } });

export const savePetPosition = () => invoke<void>("save_pet_position");

export const petConfig = () =>
  invoke<{ active: ProviderId; sprite: number; custom_api_endpoint?: string | null }>("pet_config");

export const petInputRegion = (
  x: number,
  y: number,
  width: number,
  height: number,
) => invoke<void>("pet_input_region", { x, y, width, height });

export type ModelStatus = {
  installed: boolean;
  downloading: boolean;
  progress: number;
  error: string | null;
};
export type VoiceStatus = {
  holdSupported: boolean;
  config: VoiceConfig;
  base: ModelStatus;
  small: ModelStatus;
  /** Null where Transcribe 2 Nano can't run. */
  nano: ModelStatus | null;
  /** The model a recording would use now; null when none is installed. */
  inUse: ModelId | null;
  /** The first-launch download is waiting for a yes, because the connection is metered. */
  askFirst: boolean;
  activeSession: number | null;
};
export type VoiceEvent = { sessionId: number } & (
  | { kind: "recording"; elapsedMs: number; level: number }
  | { kind: "transcribing" }
  | { kind: "transcript"; text: string; confidence: number }
  | { kind: "silence" | "cancelled" }
  | { kind: "error"; message: string }
);
export const voiceReject = (requestId: number) =>
  invoke<boolean>("voice_reject", { requestId });
export const voiceStart = (requestId: number | null) =>
  invoke<number>("voice_start", { requestId });
export const voiceStop = (sessionId: number) =>
  invoke<void>("voice_stop", { sessionId });
export const voiceCancel = () => invoke<void>("voice_cancel");
export const voiceStatus = (reveal = false) =>
  invoke<VoiceStatus>("voice_status", { reveal });
/** The `voice-model-progress` event. A download has ended at progress 1 or with an error. */
export type ModelProgress = { model: ModelId; progress: number; error: string | null };
export const downloadEnded = ({ progress, error }: ModelProgress) => progress >= 1 || error !== null;
export const voiceModelDownload = (model: ModelId) =>
  invoke<void>("voice_model_download", { model });
export const voiceModelDownloadCancel = () =>
  invoke<void>("voice_model_download_cancel");
/** Turns down the first-launch download, for good. */
export const voiceSetupDecline = () => invoke<void>("voice_setup_decline");
export const openVoiceSettings = () => invoke<void>("open_voice_settings");

export type HotkeyStatus = {
  accelerator: string;
  active: boolean;
  error: string | null;
};
export const hotkeyStatus = () =>
  invoke<{ chat: HotkeyStatus; snip: HotkeyStatus; voice: HotkeyStatus; abort: HotkeyStatus }>(
    "hotkey_status",
  );
export const petHide = () => invoke<void>("pet_hide");

export type SnipRect = { x: number; y: number; width: number; height: number };
export type SnipReady = {
  thumb: string;
  width: number;
  height: number;
  selectionId?: number;
};
export const petSnipAvailable = () => invoke<boolean>("pet_snip_available");
export const petSnipStart = () => invoke<void>("pet_snip_start");
export const petSnipClear = () => invoke<void>("pet_snip_clear");
/** Drops the workers circled for the next prompt. */
export const circledClear = () => invoke<void>("circled_clear");
export const snipCommit = (rect: SnipRect) =>
  invoke<void>("snip_commit", { rect });
export const snipCancel = () => invoke<void>("snip_cancel");

export type EntryKind = "user" | "assistant" | "tool" | "permission" | "error" | "worker";
export interface ThreadEntry { kind: EntryKind; text: string; at_ms: number; from?: string }
export interface Thread { id: string; started_ms: number; entries: ThreadEntry[] }
export interface ThreadFile {
  id: string;
  title: string;
  started_ms: number;
  entries: number;
  bytes: number;
}
export const threadFiles = () => invoke<{ dir: string; current: string | null; threads: ThreadFile[] }>("thread_files");
export const threadRead = (id: string) => invoke<Thread>("thread_read", { id });
export const threadDelete = (id: string) => invoke<void>("thread_delete", { id });

/** What the panel shows in the notch prompt beside any confirm request. */
export interface Notice { error: string | null; disclosure: string | null; speaking: string | null }
export type NoticeReply = "send" | "cancel" | "dismiss" | "stop_speech";
export const notchNotice = (notice: Notice) => invoke<void>("notch_notice", { notice });
export const notchReply = (reply: NoticeReply) => invoke<void>("notch_reply", { reply });
