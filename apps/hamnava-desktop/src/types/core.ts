/** Mirrors hamnava_core::CoreEvent for the frontend. Variant names and
 * shapes must match the Rust enum exactly, since events cross the IPC
 * boundary as tagged JSON via serde's default enum representation. */
/** `SessionState` as serde writes it: a bare snake_case string, except
 * the agent sub-machine, which is `{ agent: "<sub-state>" }`. */
export type SessionState = string | { agent: string };

/** Mirrors hamnava_core::RiskLevel (snake_case on the wire). */
export type RiskLevel = "low" | "medium" | "high";

/** Mirrors hamnava_core::ConfirmDecision (snake_case on the wire). */
export type ConfirmDecision = "approve" | "deny";

/** Integer ten-thousandths of the monitor, mirroring hamnava-core's DrawShape. */
export interface DrawShape {
  kind: "arrow" | "circle" | "box" | "path" | "label" | "point" | "click" | "underline" | "spotlight";
  points: [number, number][];
  text: string;
}

/** A background worker's id, as Rust serialises it: `w1`, `w2`, … */
export type WorkerId = string;

/** Where a worker is in its life. */
export type WorkerStatus =
  | "working"
  | "waiting_approval"
  | "parked"
  | "done"
  | "blocked"
  | "stopped"
  | "failed";

/** One step on a worker's task list. */
export interface TaskItem { text: string; done: boolean }

/** One worker as the roster shows it. */
export interface WorkerInfo {
  id: WorkerId;
  name: string;
  brief: string;
  tasks: TaskItem[];
  status: WorkerStatus;
}

/** Which worker a confirm card is for. */
export interface WorkerLabel { id: WorkerId; name: string }

export type CoreEvent =
  | { Draw: { bounds: { x: number; y: number; width: number; height: number }; shapes: DrawShape[]; hold_ms: number } }
  | { StateChanged: { from: SessionState; to: SessionState } }
  | { TextDelta: { text: string } }
  | { ResponseComplete: { message_id: string; usage: unknown | null } }
  | { QuestionAsked: { action_id: string; question: string } }
  | { ConfirmRequested: { action_id: string; summary: string; risk: RiskLevel; details?: ConfirmDetails | null; computer_use?: boolean; worker?: WorkerLabel; steps?: string[] } }
  | { WorkerSpawned: { worker: WorkerInfo } }
  | { WorkerStatusChanged: { id: WorkerId; status: WorkerStatus } }
  | { WorkerTasksChanged: { id: WorkerId; tasks: TaskItem[] } }
  | { WorkerEnded: { id: WorkerId; name: string; status: WorkerStatus; summary: string } }
  | { AgentStep: { step: number; tool: string; outcome: unknown } }
  | { AgentSaid: { text: string } }
  | { ToolStarted: { tool: string; drives_input: boolean } }
  | { CloudRequestActive: { provider: string; active: boolean } }
  | { MemoryWritten: { nodes: number; tentative: number } }
  | { CapabilityReport: unknown }
  | { Failed: { correlation_id: string; kind: string; user_message: string } };

/** Config shape mirrored for the Settings form; kept intentionally loose
 * (not every field is edited in M2's minimal UI) rather than duplicating
 * every field of hamnava_core::Config by hand. */
export interface PanelConfig {
  anchor: string;
  width: number;
  height: number;
  hotkey: string;
  snip_hotkey: string;
  abort_hotkey: string;
  show_in_captures: boolean;
  x: number | null;
  y: number | null;
}

export interface AgentConfig {
  available: boolean;
}

/** The two user-editable parts of the system prompt. */
export interface PromptConfig {
  soul: string;
  part_two: string;
}

export type ProviderId = "ollama" | "anthropic" | "open_ai_compat" | "custom_api" | "credits";

export interface OllamaConfig {
  endpoint: string;
  model: string;
}

export interface AnthropicConfig {
  model: string;
  effort: "low" | "medium" | "high" | "x_high" | "max";
  disclosure_acknowledged: boolean;
}

export interface OpenAiCompatConfig {
  base_url: string;
  model: string;
  disclosure_acknowledged: boolean;
  /** OpenAI's priority tier: faster replies, billed higher. */
  fast?: boolean;
  /** How hard the model thinks; empty means Auto. */
  effort?: "off" | "low" | "medium" | "high" | null;
}

export interface ProviderConfig {
  active: ProviderId;
  credits_enabled: boolean;
  /** Empty/missing IDs reuse the main model for that provider. */
  find_on_screen_models?: Partial<Record<ProviderId, string>>;
  ollama: OllamaConfig;
  anthropic: AnthropicConfig;
  openai_compat: OpenAiCompatConfig;
  /** Optional for legacy snapshots; the backend supplies defaults. */
  custom_api?: import("./customApi").CustomApiConfig;
}

export type ModelId = "cohere_nano" | "base_en_q5" | "small_en_q5";
export interface VoiceConfig {
  enabled: boolean;
  hotkey: string;
  mode: "hold" | "toggle";
  model: ModelId;
}

export interface ConfirmDetails {
  server: string;
  tool: string;
  arguments_json: string;
  /** For a connected app: completes "Hamnava wants to …". Null for the user's own servers. */
  label: string | null;
  can_always_allow: boolean;
}
export interface McpServerConfig { name: string; command: string; args: string[]; env_keys: string[]; enabled_tools: string[]; auto_tools: string[] }
export interface ConnectorState { id: string; auto_tools: string[] }
export interface McpConfig { servers: McpServerConfig[]; connectors: ConnectorState[] }
export interface AppConfig {
  mcp: McpConfig;
  tts: import("./speech").TtsConfig;
  voice: VoiceConfig;
  panel: PanelConfig;
  agent: AgentConfig;
  approvals: ApprovalConfig;
  prompt: PromptConfig;
  provider: ProviderConfig;
}

/** Mirrors hamnava_memory::types::NodeKind — PascalCase strings, per
 * that enum's #[serde(rename_all = "PascalCase")]. */
export type MemoryNodeKind =
  | "Person"
  | "Application"
  | "Project"
  | "Preference"
  | "Fact"
  | "Task"
  | "Resource"
  | "Procedure";

/** Mirrors hamnava_memory::types::Node for the Memory tab.
 * Field names are unrenamed serde output, so snake_case here matches
 * the Rust struct verbatim (same convention as CoreEvent above). */
export interface MemoryNode {
  id: string;
  kind: MemoryNodeKind;
  name: string;
  attrs: unknown;
  salience: number;
  created_at: number;
  updated_at: number;
  pinned: boolean;
  source: string;
}

/** Per-tool agent permissions; a tool in no list uses its built-in default. */
export interface ApprovalConfig {
  builtin_auto: string[];
  builtin_ask: string[];
  builtin_never: string[];
}
