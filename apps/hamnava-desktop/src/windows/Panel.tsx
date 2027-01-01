import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type JSX,
  type MouseEvent,
} from "react";
import { listen } from "@tauri-apps/api/event";
import {
  hotkeyStatus,
  notchNotice,
  type Notice,
  type NoticeReply,
  openSettings,
  openVoiceSettings,
  petConfig,
  petHide,
  petSnipAvailable,
  petSnipStart,
  type SnipReady,
} from "../bridge/coreCommands";
import { ChatBar } from "../pet/ChatBar";
import { DictationNotice, hasNotice } from "../pet/DictationNotice";
import { DICTATION, isDictating, useDictation } from "../pet/useDictation";
import { PetSprite } from "../pet/PetSprite";
import { petPose } from "../pet/petPose";
import { VoiceIndicator } from "../pet/VoiceIndicator";
import { SoundBars } from "../pet/SoundBars";
import { usePetSpeech } from "../pet/usePetSpeech";
import { usePetChat } from "../pet/usePetChat";
import { useAgentEvents } from "../pet/useAgentEvents";
import { usePetVoice } from "../pet/usePetVoice";
import { canRecordVoice, canSubmitDraft, shouldAutoSend } from "../pet/voiceDraft";
import { usePetDrag } from "../pet/usePetDrag";
import { usePetLayout } from "../pet/usePetLayout";
import { usePetClickThrough } from "../pet/usePetClickThrough";
import { stageOpen } from "../bridge/stageCommands";
import { welcomed } from "../guide/progress";
import { playTune } from "../stage/sound";
import { duetPlayed, helloOn, loadTune } from "../stage/tune";
import type { ProviderId, WorkerLabel } from "../types/core";

type PetMode = "idle" | "bar" | "menu" | "ask";

/** What Ask sends when the user circled something but said nothing. */
const ASK_SILENT_PROMPT = "Explain what's in this screenshot.";

function providerLabel(provider: ProviderId): string {
  if (provider === "custom_api") return "your configured custom API endpoint";
  return provider === "anthropic" ? "Anthropic" : "your configured OpenAI-compatible endpoint";
}

export function Panel(): JSX.Element {
  const [mode, setMode] = useState<PetMode>("idle");
  const rootRef = useRef<HTMLDivElement>(null);
  usePetClickThrough(rootRef);
  const [draft, setDraft] = useState("");
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const [focusReady, setFocusReady] = useState(false);
  const [spriteSize, setSpriteSize] = useState(74);
  const [menuHotkey, setMenuHotkey] = useState<string | null>(null);
  const [snipAvailable, setSnipAvailable] = useState(false);
  const [snipping, setSnipping] = useState(false);
  const snippingRef = useRef(false);
  // Ask: snip + voice together, answered in the bubble with no chat bar.
  const askingRef = useRef(false);
  const selectionId = useRef<number | null>(null);
  const submitting = useRef(false);
  const submitGeneration = useRef(0);
  const chat = usePetChat();
  const agent = useAgentEvents();
  // First launch: the Duet, then setup in Settings. Every later one: our tune as a hello.
  const launched = useRef(false);
  useEffect(() => {
    if (launched.current) return;
    launched.current = true;
    const setUp = (): void => void openSettings().catch(() => undefined);
    if (!welcomed() && !duetPlayed()) {
      stageOpen().then((opened) => { if (!opened) setUp(); }).catch(setUp);
      return;
    }
    if (!welcomed()) setUp();
    const tune = loadTune();
    if (tune && helloOn()) playTune(tune, { gain: 0.05 });
  }, []);
  const speech = usePetSpeech();
  const submitAsk = (text: string): void => {
    // The question is out; later voice is ordinary agent dictation again.
    askingRef.current = false;
    void submitText(text || ASK_SILENT_PROMPT);
  };
  const voice = usePetVoice({
    busy: chat.busy,
    draft: askingRef.current ? "" : draft,
    snipping: snipping && !askingRef.current,
    disclosure: chat.pendingDisclosure !== null,
    isSnipping: () => snippingRef.current && !askingRef.current,
    isSubmitting: () => submitting.current,
    onTranscript: (text, confidence) => {
      if (askingRef.current) {
        submitAsk(text);
        return;
      }
      // Talking is the main way in: a clear transcript goes straight to the pet.
      if (shouldAutoSend(confidence)) {
        void submitText(text);
        return;
      }
      setDraft(text);
      setFocusReady(true);
    },
    onSilence: () => {
      if (!askingRef.current) return false;
      submitAsk("");
      return true;
    },
    onOpen: () => {
      if (askingRef.current) return;
      setFocusReady(false);
      setMode("bar");
    },
    notify: chat.notify,
  });
  const voiceRef = useRef(voice);
  voiceRef.current = voice;
  const recording =
    voice.phase === "recording" || voice.phase === "transcribing";
  const dictation = useDictation();
  const wide = hasNotice(dictation.status) || mode !== "idle" || agent.active || agent.pendingConfirm !== null ||
    agent.pendingQuestion !== null;
  const { aboveRef, belowRef } = usePetLayout(
    wide,
    mode === "bar" && !recording && !snipping && focusReady,
    spriteSize,
  );

  const close = useCallback((): void => {
    submitGeneration.current += 1;
    submitting.current = false;
    void voice.cancel();
    void speech.stop();
    chat.clear();
    setDraft("");
    setFocusReady(false);
    setMode("idle");
    askingRef.current = false;
    snippingRef.current = false;
    selectionId.current = null;
    setSnipping(false);
  }, [voice.cancel, speech.stop, chat.clear]);
  // The pet's tool icons are gone (Settings lives in the taskbar); a click only dismisses.
  const handlers = usePetDrag(() => {
    if (mode !== "idle") close();
  });

  useEffect(() => {
    chat.clear();
  }, [chat.clear]);
  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    petConfig()
      .then((config) => {
        setSpriteSize(config.sprite);
        document.documentElement.style.setProperty(
          "--sprite-size",
          `${config.sprite}px`,
        );
      })
      .catch(() => undefined);
    petSnipAvailable()
      .then(setSnipAvailable)
      .catch(() => setSnipAvailable(false));
  }, []);

  const protectedRef = useRef({
    busy: chat.busy,
    recording,
    disclosure: chat.pendingDisclosure !== null,
  });
  protectedRef.current = {
    busy: chat.busy,
    recording,
    disclosure: chat.pendingDisclosure !== null,
  };
  const startSnip = useCallback((): void => {
    const current = protectedRef.current;
    if (
      snippingRef.current ||
      current.busy ||
      current.recording ||
      current.disclosure ||
      submitting.current
    )
      return;
    snippingRef.current = true;
    selectionId.current = null;
    setSnipping(true);
    setMode("bar");
    (document.activeElement as HTMLElement | null)?.blur();
    void petSnipStart().catch(() => {
      snippingRef.current = false;
      setSnipping(false);
      chat.notify(
        "Couldn't start selection. Your draft and attachment are unchanged.",
      );
    });
  }, [chat.notify]);
  const startAsk = useCallback((): void => {
    const current = protectedRef.current;
    // Pressed again mid-Ask: Rust tells the overlay to finish.
    if (askingRef.current && snippingRef.current) {
      void petSnipStart().catch(() => undefined);
      return;
    }
    if (snippingRef.current || current.busy || current.recording || current.disclosure || submitting.current)
      return;
    askingRef.current = true;
    snippingRef.current = true;
    selectionId.current = null;
    setSnipping(true);
    setMode("ask");
    // Snip first: it refuses to start while voice is live, voice no longer minds a snip.
    void petSnipStart()
      // A selection that already failed or was cancelled must not open the mic.
      .then(() => (askingRef.current && snippingRef.current ? voiceRef.current.start() : undefined))
      .catch(() => {
        askingRef.current = false;
        snippingRef.current = false;
        setSnipping(false);
        chat.notify("Couldn't start selection.");
      });
  }, [chat.notify]);
  const openBar = (): void => {
    askingRef.current = false;
    setFocusReady(true);
    setMode("bar");
  };

  useEffect(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];
    const keep = (fn: () => void): void => {
      if (disposed) fn();
      else unlisteners.push(fn);
    };
    void listen("pet-snip", startAsk).then(keep);
    void listen<number>("snip-started", ({ payload }) => {
      if (snippingRef.current) selectionId.current = payload;
    }).then(keep);
    void listen<{ selectionId: number; workers: WorkerLabel[] }>("workers-circled", ({ payload }) => {
      if (!snippingRef.current || selectionId.current !== payload.selectionId) return;
      if (!askingRef.current) setMode("bar");
      chat.attachCircled(payload.workers);
    }).then(keep);
    void listen<SnipReady>("snip-ready", ({ payload }) => {
      if (
        payload.selectionId !== undefined &&
        (!snippingRef.current || selectionId.current !== payload.selectionId)
      )
        return;
      if (!askingRef.current) setMode("bar");
      chat.attachSnip(payload.thumb);
    }).then(keep);
    void listen<string | { selectionId: number; message: string }>(
      "snip-error",
      ({ payload }) => {
        if (
          typeof payload !== "string" &&
          (!snippingRef.current || selectionId.current !== payload.selectionId)
        )
          return;
        if (!askingRef.current) setMode("bar");
        chat.notify(typeof payload === "string" ? payload : payload.message);
      },
    ).then(keep);
    void listen<{
      outcome: "ready" | "cancelled" | "error";
      selectionId?: number;
    }>("snip-ended", ({ payload }) => {
      if (
        !snippingRef.current ||
        (payload.selectionId !== undefined &&
          selectionId.current !== payload.selectionId)
      )
        return;
      selectionId.current = null;
      snippingRef.current = false;
      setSnipping(false);
      if (askingRef.current) {
        const live = voiceRef.current;
        // Finishing the circle ends the question; the transcript then sends it.
        if (payload.outcome !== "ready") {
          askingRef.current = false;
          void live.cancel();
          setMode("idle");
        } else if (live.phase === "recording" && !live.pending) void live.stop();
        else {
          void live.cancel();
          submitAsk("");
        }
        return;
      }
      setFocusReady(draftRef.current.trim().length > 0);
    }).then(keep);
    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    };
  }, [startAsk, chat.attachSnip, chat.attachCircled, chat.notify]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen("pet-toggle-chat", () => {
      if (mode === "bar") close();
      else openBar();
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [mode, close]);
  useEffect(() => {
    const onBlur = (): void => {
      if (mode === "menu") close();
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [mode, close]);
  useEffect(() => {
    const onKeyDown = (evt: KeyboardEvent): void => {
      if (evt.key !== "Escape" || evt.isComposing || snippingRef.current)
        return;
      if (recording && !askingRef.current) {
        void voice.cancel();
        setFocusReady(true);
        setMode("bar");
      } else close();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [recording, voice.cancel, close]);

  const sendDraft = async (): Promise<void> => {
    if (
      !canSubmitDraft({
        text: draft,
        phase: voice.phase,
        busy: chat.busy,
        snipping: snippingRef.current,
        disclosure: chat.pendingDisclosure !== null,
        composing: false,
        submitting: submitting.current,
      })
    )
      return;
    await submitText(draft);
  };
  async function submitText(value: string): Promise<void> {
    submitting.current = true;
    const token = ++submitGeneration.current;
    try {
      const outcome = await chat.send(value);
      if (submitGeneration.current !== token) return;
      if (outcome !== "rejected") {
        setDraft((current) => (current === value ? "" : current));
        if (outcome === "submitted") voice.reset();
      }
    } finally {
      if (submitGeneration.current === token) submitting.current = false;
    }
  }
  useEffect(() => {
    if (
      voice.phase === "heard" &&
      !draft.trim() &&
      chat.pendingDisclosure === null &&
      chat.reply !== null
    )
      voice.reset();
  }, [voice.phase, draft, chat.pendingDisclosure, chat.reply, voice.reset]);

  const openMenu = (evt: MouseEvent): void => {
    evt.preventDefault();
    if (!(evt.target instanceof Element) || !evt.target.closest(".pet-sprite"))
      return;
    if (recording) {
      void voice.cancel();
      setMode("bar");
      return;
    }
    hotkeyStatus()
      .then((status) =>
        setMenuHotkey(status.snip.active ? status.snip.accelerator : null),
      )
      .catch(() => setMenuHotkey(null))
      .finally(() => setMode("menu"));
  };
  const canRecord =
    voice.ready?.config.enabled !== false &&
    canRecordVoice({
      text: draft,
      phase: voice.phase,
      busy: chat.busy,
      snipping,
      disclosure: chat.pendingDisclosure !== null,
    });

  // Errors, the provider disclosure and the speaking notice live in the notch.
  const notice: Notice = {
    error: chat.error ?? speech.error,
    disclosure: chat.pendingDisclosure
      ? chat.pendingDisclosure.endpoint ?? providerLabel(chat.pendingDisclosure.provider)
      : null,
    speaking: speech.phase === "idle" ? null : speech.phase === "preparing" ? "Preparing speech" : "Speaking",
  };
  const noticeKey = JSON.stringify(notice);
  useEffect(() => {
    void notchNotice(JSON.parse(noticeKey) as Notice).catch(() => undefined);
  }, [noticeKey]);
  const answerNotice = useRef<(reply: NoticeReply) => void>(() => undefined);
  answerNotice.current = (reply) => {
    if (reply === "send") void chat.confirmDisclosure();
    else if (reply === "cancel") {
      const text = chat.pendingDisclosure?.text;
      chat.cancelDisclosure();
      if (text) setDraft((current) => current || text);
    } else if (reply === "dismiss") {
      chat.dismissError();
      speech.dismissError();
    } else void speech.stop();
  };
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<NoticeReply>("notch-reply", ({ payload }) => answerNotice.current(payload)).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <div ref={rootRef} className={`pet-root${wide ? " wide" : ""}`} onContextMenu={openMenu}>
      <div ref={aboveRef} className="pet-above">
        <DictationNotice status={dictation.status} />
        {mode === "bar" && voice.phase === "error" && (
          <button
            type="button"
            className="voice-fix"
            onClick={() => void openVoiceSettings()}
          >
            Fix voice input
          </button>
        )}
      </div>
      <PetSprite
        handlers={handlers}
        pose={
          isDictating(dictation.status)
            ? DICTATION[dictation.status].pose
            : petPose(agent.sessionState, voice.phase, speech.phase)
        }
      />
      <div ref={belowRef} className="pet-below">
        {mode !== "bar" && voice.hint && (
          <span className="visually-hidden" role="status">
            {voice.hint}
          </span>
        )}
        {isDictating(dictation.status) ? (
          <SoundBars
            tone="dictation"
            label={DICTATION[dictation.status].label}
            level={dictation.level}
          />
        ) : (
          mode === "ask" && recording && <SoundBars level={voice.level} />
        )}
        {mode === "bar" &&
          (recording ? (
            <div className="voice-control">
              <VoiceIndicator
                level={voice.level}
                elapsedMs={voice.elapsedMs}
                transcribing={voice.phase === "transcribing"}
                pending={voice.pending}
              />
              {voice.phase === "recording" && (
                <button type="button" onClick={() => void voice.stop()}>
                  Stop
                </button>
              )}
              <button
                type="button"
                aria-label="Cancel voice"
                onClick={() => void voice.cancel()}
              >
                ×
              </button>
              <small>Audio stays on this device</small>
            </div>
          ) : (
            <>
              <ChatBar
                disabled={chat.busy}
                canStop={chat.canStop}
                onStop={chat.stop}
                text={draft}
                onTextChange={setDraft}
                onSubmit={sendDraft}
                phase={voice.phase}
                snipping={snipping}
                disclosure={chat.pendingDisclosure !== null}
                focusInput={focusReady && !snipping}
                onActivate={() => setFocusReady(true)}
                snip={chat.snip}
                onRemoveSnip={chat.removeSnip}
                circled={chat.circled}
                onRemoveCircled={chat.removeCircled}
                onSnip={startSnip}
                snipAvailable={snipAvailable}
                onRecord={() => void voice.start()}
                recordAvailable={canRecord}
                voiceHint={
                  voice.hint ?? (voice.phase === "heard" && !shouldAutoSend(voice.confidence ?? 0)
                    ? "I'm not sure I heard that right. Hold the shortcut to try again, or edit and send."
                    : undefined)
                }
              />
            </>
          ))}
        {mode === "menu" && (
          <div className="pet-menu" role="menu">
            <button
              type="button"
              role="menuitem"
              className="pet-menu-item"
              disabled={menuHotkey === null}
              onClick={() => {
                close();
                void petHide();
              }}
            >
              Hide pet
            </button>
            <small className="pet-menu-hint">
              {menuHotkey
                ? `Press ${menuHotkey} to bring it back`
                : "Set a working hotkey in Settings first"}
            </small>
          </div>
        )}
      </div>
    </div>
  );
}
