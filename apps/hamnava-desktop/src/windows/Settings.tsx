import { useCallback, useEffect, useRef, useState, type JSX } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "sonner";
import {
  getConfig,
  hotkeyStatus,
  quitApp,
  setApiKey,
  setConfig,
  setProvider,
  voiceStatus,
  voiceModelDownload,
  voiceModelDownloadCancel,
  voiceSetupDecline,
  downloadEnded,
  type ModelProgress,
  type VoiceStatus,
} from "../bridge/coreCommands";
import {
  BrainIcon,
  CheckIcon,
  FolderIcon,
  MessagesSquareIcon,
  KeyboardIcon,
  KeyRoundIcon,
  MessageSquareTextIcon,
  MicIcon,
  PawPrintIcon,
  PlugIcon,
  ShieldIcon,
  Volume2Icon,
  WrenchIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Toaster } from "@/components/ui/sonner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AccountSettings } from "../settings/AccountSettings";
import { VoiceOutputSettings } from "../settings/VoiceOutputSettings";
import { MemoryTab } from "./MemoryTab";
import { HistoryTab } from "./HistoryTab";
import { ApprovalsSection } from "./settings/ApprovalsSection";
import { ConnectorsSection } from "./settings/ConnectorsSection";
import { DictationSection } from "./settings/DictationSection";
import { FoldersSection } from "./settings/FoldersSection";
import { McpSettings } from "./settings/McpSettings";
import { PermissionsSection } from "./settings/PermissionsSection";
import { PetSection, type Hotkeys } from "./settings/PetSection";
import { PrivacySection } from "./settings/PrivacySection";
import { PromptSection } from "./settings/PromptSection";
import { ProviderSection } from "./settings/ProviderSection";
import { VoiceSection } from "./settings/VoiceSection";
import { Guide, type ModelCheck } from "./settings/Guide";
import { checkModel } from "./settings/checkModel";
import { creditsDisable } from "../bridge/accountCommands";
import { stageOpen } from "../bridge/stageCommands";
import { loadProgress, markWelcomed, PAGE, saveProgress, START, welcomed, type Finished, type Progress, type Stop } from "../guide/progress";
import type { AppConfig } from "../types/core";

/** One Explorer-style nav pane holds every page, grouped (design/DESIGN-SYSTEM.md). */
const SECTIONS = [
  { id: "provider", label: "Model", group: "Assistant", Icon: KeyRoundIcon },
  { id: "voice", label: "Voice input", group: "Assistant", Icon: MicIcon },
  { id: "dictation", label: "Dictation", group: "Assistant", Icon: KeyboardIcon },
  { id: "speech", label: "Voice output", group: "Assistant", Icon: Volume2Icon },
  { id: "prompt", label: "Prompt", group: "Assistant", Icon: MessageSquareTextIcon },
  { id: "pet", label: "Pet", group: "Pet", Icon: PawPrintIcon },
  { id: "privacy", label: "Privacy", group: "Pet", Icon: ShieldIcon },
  { id: "connectors", label: "Connectors", group: "Agent", Icon: PlugIcon },
  { id: "tools", label: "Tools", group: "Agent", Icon: WrenchIcon },
  { id: "folders", label: "Folders", group: "Agent", Icon: FolderIcon },
] as const;
const VIEWS = [
  { id: "memory", label: "Memory", group: "Library", Icon: BrainIcon },
  { id: "history", label: "Conversations", group: "Library", Icon: MessagesSquareIcon },
] as const;
const NAV = [...SECTIONS, ...VIEWS];
type SectionId = (typeof SECTIONS)[number]["id"];
type View = "settings" | "memory" | "history";

/** Where `VoiceStatus` keeps each model. */
const STATUS_KEY = { cohere_nano: "nano", base_en_q5: "base", small_en_q5: "small" } as const;

type Notice = { kind: "ok" | "error"; text: string } | null;

/** The window opens on Memory via `#memory` and on Voice via `#voice`. */
function locationTarget(): { view: View; section: SectionId | null } {
  const hash = window.location.hash;
  if (hash === "#memory") return { view: "memory", section: null };
  if (hash === "#voice") return { view: "settings", section: "voice" };
  return { view: "settings", section: null };
}

function canonicalHotkey(value: string): string {
  const aliases: Record<string, string> = {
    ctrl: "control",
    option: "alt",
    cmd: "super",
    command: "super",
    meta: "super",
    win: "super",
  };
  return value
    .toLowerCase()
    .split("+")
    .map((part) => aliases[part.trim()] ?? part.trim())
    .filter(Boolean)
    .sort()
    .join("+");
}

/** Rust `WindowError`s arrive as `{ Variant: "message" }`; plain strings pass through. */
function errorText(err: unknown): string | null {
  if (typeof err === "string") return err;
  if (err !== null && typeof err === "object") {
    if ("message" in err && typeof err.message === "string") return err.message;
    const first = Object.values(err)[0];
    if (typeof first === "string") return first;
  }
  return null;
}

export function Settings(): JSX.Element {
  const [config, setLocalConfig] = useState<AppConfig | null>(null);
  // What Settings last read from disk; edits are measured against it.
  const loaded = useRef<AppConfig | null>(null);
  const [apiKey, setApiKeyInput] = useState("");
  const [apiKeyRevision, setApiKeyRevision] = useState(0);
  const [savedCredentialRevision, setSavedCredentialRevision] = useState(0);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [hotkeys, setHotkeys] = useState<Hotkeys | null>(null);
  const [voice, setVoice] = useState<VoiceStatus | null>(null);
  const [setupPending, setSetupPending] = useState(false);
  const [guide, setGuide] = useState<Progress | null>(() => (welcomed() ? null : loadProgress()));
  const [modelCheck, setModelCheck] = useState<ModelCheck>({ state: "idle" });
  // Counts up on every check and step, so a slow answer never lands on a later step.
  const checkRun = useRef(0);
  // With nothing saved yet this window starts hidden, to leave the screen to the Duet.
  useEffect(() => {
    if (!welcomed()) return;
    try {
      void getCurrentWindow().show().catch(() => undefined);
    } catch {
      // Not running inside Tauri.
    }
  }, []);
  const setupGuard = useRef(false);
  const [view, setView] = useState<View>(() => locationTarget().view);
  const [section, setSection] = useState<SectionId>(
    () => locationTarget().section ?? "provider",
  );
  const [sectionRequest, requestSection] = useState(0);
  const voiceHeading = useRef<HTMLHeadingElement>(null);
  const focusVoice = useRef(window.location.hash === "#voice");

  const updateApiKeyInput = useCallback((value: string): void => {
    setApiKeyInput(value);
    setApiKeyRevision((revision) => revision + 1);
  }, []);

  const refreshVoice = useCallback(async (): Promise<void> => {
    try {
      setVoice(await voiceStatus());
    } catch {
      setNotice({ kind: "error", text: "Couldn't read local voice setup." });
    }
  }, []);

  useEffect(() => {
    document.body.classList.add("manage");
    return () => document.body.classList.remove("manage");
  }, []);

  useEffect(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void): void => {
      if (disposed) fn();
      else unlisteners.push(fn);
    };
    const openVoice = (): void => {
      focusVoice.current = true;
      setView("settings");
      setSection("voice");
      requestSection((value) => value + 1);
    };
    const hash = (): void => {
      if (window.location.hash === "#voice") openVoice();
      else if (window.location.hash === "#memory") setView("memory");
    };
    window.addEventListener("hashchange", hash);
    void refreshVoice();
    // The first-launch decision may land while the listeners are still being set up.
    void listen("voice-setup-changed", () => void refreshVoice()).then((stop) => {
      keep(stop);
      if (!disposed) void refreshVoice();
    });
    void listen<string>("settings-section", ({ payload }) => {
      if (payload === "voice") openVoice();
    }).then(keep);
    void listen<ModelProgress>("voice-model-progress", ({ payload }) => {
      if (downloadEnded(payload)) {
        void refreshVoice();
        return;
      }
      const key = STATUS_KEY[payload.model];
      setVoice((current) => {
        const status = current?.[key];
        if (!current || !status) return current;
        return {
          ...current,
          askFirst: false,
          [key]: { ...status, downloading: true, progress: payload.progress, error: null },
        };
      });
    }).then(keep);
    return () => {
      disposed = true;
      window.removeEventListener("hashchange", hash);
      unlisteners.forEach((fn) => fn());
    };
  }, [refreshVoice]);

  useEffect(() => {
    if (
      config &&
      view === "settings" &&
      section === "voice" &&
      focusVoice.current &&
      voiceHeading.current
    ) {
      voiceHeading.current.scrollIntoView({ block: "start" });
      voiceHeading.current.focus();
      focusVoice.current = false;
    }
  }, [config, view, section, sectionRequest]);

  const modelDownloading =
    voice !== null &&
    [voice.nano, voice.base, voice.small].some((status) => status?.downloading);
  useEffect(() => {
    if (!modelDownloading) return;
    const timer = setInterval(() => {
      void refreshVoice();
    }, 750);
    return () => clearInterval(timer);
  }, [modelDownloading, refreshVoice]);

  useEffect(() => {
    hotkeyStatus()
      .then(setHotkeys)
      .catch(() => undefined);
    getConfig()
      .then((fresh) => {
        loaded.current = fresh;
        setLocalConfig(fresh);
      })
      .catch(() =>
        setNotice({ kind: "error", text: "Couldn't load settings." }),
      );
  }, []);

  // The window is hidden, not closed, so a confirm card's Always allow can
  // land on disk while it is open: re-read when it regains focus, unless
  // the form has unsaved edits.
  useEffect(() => {
    const reload = (): void => {
      getConfig()
        .then((fresh) =>
          setLocalConfig((current) => {
            if (JSON.stringify(current) !== JSON.stringify(loaded.current)) return current;
            loaded.current = fresh;
            return fresh;
          }),
        )
        .catch(() => undefined);
    };
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, []);

  // Credits are switched by their own command. Take only that from disk: this runs every
  // time the Model page opens, and the rest of the form may hold unsaved edits.
  const syncCredits = (): void => {
    getConfig()
      .then(({ provider: { credits_enabled } }) => {
        const sync = (current: AppConfig | null): AppConfig | null =>
          current && { ...current, provider: { ...current.provider, credits_enabled } };
        loaded.current = sync(loaded.current);
        setLocalConfig(sync);
      })
      .catch(() => setNotice({ kind: "error", text: "Couldn't reload settings." }));
  };

  const active = config?.provider.active;
  const needsKey =
    config !== null &&
    active !== "ollama" &&
    (active !== "custom_api" || config.provider.custom_api?.auth_header !== "");

  const onSave = async (): Promise<void> => {
    if (!config || !active) return;
    setSaving(true);
    setNotice(null);
    try {
      const keys = [
        config.panel.hotkey,
        config.panel.snip_hotkey,
        config.panel.abort_hotkey,
        ...(config.voice.enabled ? [config.voice.hotkey] : []),
      ]
        .map(canonicalHotkey)
        .filter(Boolean);
      if (new Set(keys).size !== keys.length) {
        setNotice({
          kind: "error",
          text: "Choose different shortcuts for agent, ask, stop, and voice.",
        });
        return;
      }
      // MCP "always allow" can change from a dialog while this form is open.
      const fresh = await getConfig();
      const saved = { ...config, mcp: rebaseMcpApprovals(loaded.current?.mcp, config.mcp, fresh.mcp) };
      await setConfig(saved);
      loaded.current = saved;
      setLocalConfig(saved);
      await setProvider(active);
      if (needsKey && apiKey.trim().length > 0) {
        if (active === "custom_api")
          await setApiKey(
            active,
            apiKey.trim(),
            config.provider.custom_api?.endpoint,
          );
        else await setApiKey(active, apiKey.trim());
        setSavedCredentialRevision((revision) => revision + 1);
        updateApiKeyInput("");
      }
      toast.success("Saved");
      setHotkeys(await hotkeyStatus());
      await refreshVoice();
      if (guide?.stop === "key" || guide?.stop === "local") {
        const run = ++checkRun.current;
        setModelCheck({ state: "checking" });
        const result = await checkModel(saved);
        if (run === checkRun.current) setModelCheck(result);
      }
    } catch (err) {
      const text =
        errorText(err) ?? "Couldn't save. Is the system keychain unlocked?";
      setNotice({ kind: "error", text });
    } finally {
      setSaving(false);
    }
  };

  const setup = async (change: () => Promise<void>): Promise<void> => {
    if (setupGuard.current) return;
    setupGuard.current = true;
    setSetupPending(true);
    setNotice(null);
    try {
      await change();
      await refreshVoice();
    } catch (error) {
      setNotice({
        kind: "error",
        text:
          errorText(error) ?? "Couldn't update the local model. Please retry.",
      });
    } finally {
      setupGuard.current = false;
      setSetupPending(false);
    }
  };

  const patchProvider = (patch: Partial<AppConfig["provider"]>): void => {
    if (config)
      setLocalConfig({ ...config, provider: { ...config.provider, ...patch } });
  };

  const page = view === "settings" ? section : view;
  const openPage = (next: string): void => {
    if (next === "memory" || next === "history") setView(next);
    else {
      setView("settings");
      setSection(next as SectionId);
    }
  };

  const goTo = (stop: Stop, finished?: Finished): void => {
    if (!guide) return;
    const next = {
      stop,
      finished: finished && !guide.finished.includes(finished) ? [...guide.finished, finished] : guide.finished,
    };
    saveProgress(next);
    setGuide(next);
    checkRun.current += 1;
    setModelCheck({ state: "idle" });
    const page = PAGE[stop];
    if (page) openPage(page);
  };
  const chooseWay = (way: "credits" | "key" | "local"): void => {
    if (way !== "credits") {
      // Starter credits would go on answering instead of the chosen provider.
      if (config?.provider.credits_enabled) void creditsDisable().then(syncCredits).catch(() => undefined);
      if (way === "local") patchProvider({ active: "ollama" });
      else if (active === "ollama") patchProvider({ active: "anthropic" });
    }
    goTo(way);
  };
  const finishGuide = (): void => {
    markWelcomed();
    setGuide(null);
  };
  const replay = (): void => {
    stageOpen()
      .then((opened) => {
        if (!opened) return;
        // Once the stage covers this window; before that the pet would point through it.
        const begin = (): void => {
          checkRun.current += 1;
          setModelCheck({ state: "idle" });
          setGuide(START);
          openPage("provider");
        };
        window.addEventListener("blur", begin, { once: true });
      })
      .catch(() => toast.error("Could not play the welcome."));
  };

  return (
    <Tabs
      orientation="vertical"
      value={page}
      onValueChange={openPage}
      className="h-screen gap-0 bg-background text-foreground"
    >

      {/* min-w-0: without it, long unwrapped lines (history tool notes) widen the page past the window. */}
      <div className="flex min-h-0 min-w-0 flex-1">
        <TabsList
          variant="line"
          aria-label="Hamnava pages"
          className="aero-nav h-full w-[200px] shrink-0 items-stretch justify-start gap-0.5 rounded-none border-r px-2 py-3"
        >
          <span className="mx-2.5 mb-1 font-[family-name:var(--font-display)] text-[15px] font-semibold">
            Hamnava
          </span>
          {NAV.map(({ id, label, group, Icon }, index) => (
            <div key={id} className="contents">
              {NAV[index - 1]?.group !== group && (
                <span className="mx-2.5 mt-3 mb-1 text-[11px] font-bold tracking-[0.08em] text-muted-foreground uppercase">
                  {group}
                </span>
              )}
              <TabsTrigger
                value={id}
                className="h-8 flex-none justify-start gap-2.5 rounded-[6px] px-2.5 text-[13.5px] font-normal text-foreground"
              >
                <span className="flex size-[18px] items-center justify-center rounded-[5px] bg-[linear-gradient(#A6F878,#55B83F)] text-primary-foreground">
                  <Icon className="size-3" aria-hidden />
                </span>
                {label}
                {guide?.finished.some((done) => done === id) && <CheckIcon className="ml-auto size-3.5 text-success" aria-hidden />}
              </TabsTrigger>
            </div>
          ))}
        </TabsList>

        {view === "memory" ? (
          <div key="memory" className="min-h-0 min-w-0 flex-1 animate-[fade-in_140ms_ease-out] overflow-y-auto">
            <MemoryTab />
          </div>
        ) : view === "history" ? (
          <div key="history" className="flex min-h-0 min-w-0 flex-1 animate-[fade-in_140ms_ease-out]">
            <HistoryTab />
          </div>
        ) : (
          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            {guide && config && (
              <Guide
                progress={guide}
                page={page}
                credits={config.provider.credits_enabled}
                unsaved={
                  guide.stop === "local"
                    ? config.provider.ollama.model !== loaded.current?.provider.ollama.model
                    : apiKey.trim().length > 0
                }
                check={modelCheck}
                voice={voice}
                hotkeys={hotkeys}
                onGo={goTo}
                onChoose={chooseWay}
                onDownload={(model) => void setup(() => voiceModelDownload(model))}
                onDecline={() => void setup(voiceSetupDecline)}
                onFinish={finishGuide}
              />
            )}
            <div className="min-h-0 flex-1 overflow-y-auto px-8 py-7">
              <div key={section} className="w-full max-w-[640px] animate-[fade-in_140ms_ease-out]">
                {!config ? (
                  notice ? (
                    <p role="alert" className="text-[13px] text-destructive">
                      {notice.text}
                    </p>
                  ) : (
                    <p className="text-[13px] text-muted-foreground">Loading…</p>
                  )
                ) : section === "provider" ? (
                  <>
                    <PermissionsSection />
                    <AccountSettings onChange={syncCredits} />
                    <ProviderSection
                      config={config}
                      needsKey={needsKey}
                      apiKey={apiKey}
                      onApiKey={updateApiKeyInput}
                      onProvider={patchProvider}
                      credentialRevision={apiKeyRevision}
                      savedCredentialRevision={savedCredentialRevision}
                    />
                  </>
                ) : section === "pet" ? (
                  <PetSection
                    config={config}
                    hotkeys={hotkeys}
                    onChange={setLocalConfig}
                    onReplay={replay}
                  />
                ) : section === "privacy" ? (
                  <PrivacySection />
                ) : section === "voice" ? (
                  <VoiceSection
                    config={config}
                    voice={voice}
                    setupPending={setupPending}
                    headingRef={voiceHeading}
                    onChange={setLocalConfig}
                    onDownload={(model) => void setup(() => voiceModelDownload(model))}
                    onCancel={() => void setup(voiceModelDownloadCancel)}
                  />
                ) : section === "dictation" ? (
                  <DictationSection />
                ) : section === "speech" ? (
                  <VoiceOutputSettings />
                ) : section === "prompt" ? (
                  <PromptSection config={config} onChange={setLocalConfig} />
                ) : section === "folders" ? (
                  <FoldersSection />
                ) : section === "connectors" ? (
                  <ConnectorsSection>
                    <McpSettings
                      config={config.mcp ?? { servers: [], connectors: [] }}
                      onChange={(mcp) => setLocalConfig({ ...config, mcp })}
                    />
                  </ConnectorsSection>
                ) : (
                  <ApprovalsSection
                    config={config}
                    onChange={setLocalConfig}
                    apiKey={apiKey}
                    credentialRevision={apiKeyRevision}
                    savedCredentialRevision={savedCredentialRevision}
                  />
                )}
              </div>
            </div>

            <footer className="flex h-14 shrink-0 items-center justify-end gap-4 border-t bg-muted px-8">
              <Button
                type="button"
                variant="ghost"
                className="mr-auto font-normal"
                onClick={() => void quitApp().catch(() => toast.error("Could not quit Hamnava."))}
              >
                Quit Hamnava
              </Button>
              <p
                role={notice?.kind === "error" ? "alert" : undefined}
                className={
                  notice?.kind === "error"
                    ? "text-[13px] text-destructive"
                    : "text-[13px] text-muted-foreground"
                }
              >
                {notice?.text ?? ""}
              </p>
              <Button
                type="button"
                data-guide="save"
                disabled={saving || !config}
                onClick={() => void onSave()}
              >
                {saving ? "Saving…" : "Save changes"}
              </Button>
            </footer>
          </div>
        )}
      </div>
      <Toaster position="bottom-center" />
    </Tabs>
  );
}

type Mcp = AppConfig["mcp"];

/** Keeps each server's Always allow list as the form edited it, and every
 * other server's as it is on disk now, so a stale form never undoes a dialog's choice. */
export function rebaseMcpApprovals(base: Mcp | undefined, edited: Mcp, disk: Mcp | undefined): Mcp {
  // Configs written before MCP existed have no section to merge.
  if (!edited?.servers) return edited;
  const autoOf = (mcp: Mcp | undefined, name: string) => mcp?.servers.find((server) => server.name === name)?.auto_tools;
  return {
    ...edited,
    servers: edited.servers.map((server) => {
      const before = JSON.stringify(autoOf(base, server.name));
      const changed = before !== JSON.stringify(server.auto_tools);
      const latest = autoOf(disk, server.name);
      return changed || !latest ? server : { ...server, auto_tools: latest };
    }),
  };
}
