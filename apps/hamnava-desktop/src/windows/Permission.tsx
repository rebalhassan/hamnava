import { useEffect, useRef, useState, type JSX } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { onCoreEvent } from "../bridge/coreEvents";
import { answerQuestion, notchReply, type Notice, type NoticeReply } from "../bridge/coreCommands";
import { ConfirmCard } from "../pet/ConfirmCard";
import { QuestionCard } from "../pet/QuestionCard";
import { Button } from "@/components/ui/button";
import type { CoreEvent } from "../types/core";
import "../notch/notch.css";

type Request = Extract<CoreEvent, { ConfirmRequested: unknown }>["ConfirmRequested"];
type Question = Extract<CoreEvent, { QuestionAsked: unknown }>["QuestionAsked"];

const EMPTY: Notice = { error: null, disclosure: null, speaking: null };
/** Logical width of the notch window; Rust centres it with the same value. */
const WIDTH = 480;

const reply = (answer: NoticeReply) => () => void notchReply(answer).catch(() => undefined);

/** The notch prompt: the agent's confirm requests and questions, the provider disclosure,
 * errors and the speaking notice. Rust shows it while any is open. */
export function Permission(): JSX.Element | null {
  const [request, setRequest] = useState<Request | null>(null);
  const [question, setQuestion] = useState<Question | null>(null);
  const [notice, setNotice] = useState<Notice>(EMPTY);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.documentElement.classList.add("notch-window");
    // Same tokens and reset as the manage window, so the notch mirrors it.
    document.body.classList.add("manage");
    const unlisteners: (() => void)[] = [];
    let disposed = false;
    const keep = (fn: () => void): void => (disposed ? fn() : void unlisteners.push(fn));
    void onCoreEvent((event) => {
      if ("ConfirmRequested" in event) setRequest(event.ConfirmRequested);
      if ("QuestionAsked" in event) setQuestion(event.QuestionAsked);
    }).then(keep);
    void listen("notch-confirm-clear", () => {
      setRequest(null);
      setQuestion(null);
    }).then(keep);
    void listen<Notice>("notch-notice", ({ payload }) => setNotice(payload)).then(keep);
    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  // The window is as tall as what it shows, so the empty rest never blocks clicks.
  useEffect(() => {
    const root = rootRef.current;
    if (!root || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      const height = Math.ceil(root.getBoundingClientRect().height) + 24;
      void getCurrentWindow().setSize(new LogicalSize(WIDTH, height)).catch(() => undefined);
    });
    observer.observe(root);
    return () => observer.disconnect();
  }, []);

  const tone = request || question || notice.disclosure ? "ask" : notice.error ? "error" : "speaking";
  return (
    <div ref={rootRef} className="notch-prompt" data-tone={tone}>
      {request && (
        <ConfirmCard
          key={request.action_id}
          actionId={request.action_id}
          summary={request.summary}
          risk={request.risk}
          details={request.details ?? null}
          computerUse={request.computer_use ?? false}
          {...(request.steps ? { steps: request.steps } : {})}
          {...(request.worker ? { worker: request.worker } : {})}
        />
      )}
      {question && (
        <QuestionCard
          key={question.action_id}
          actionId={question.action_id}
          question={question.question}
          onAnswer={answerQuestion}
        />
      )}
      {!request && notice.disclosure && (
        <div className="notch-row" role="group" aria-label="Send to provider">
          <p>
            This request goes to {notice.disclosure}. Your words, any snip and memory context leave
            this device.
          </p>
          <div className="notch-actions">
            <Button type="button" variant="ghost" onClick={reply("cancel")}>Cancel</Button>
            <Button type="button" onClick={reply("send")} autoFocus>Send</Button>
          </div>
        </div>
      )}
      {notice.error && (
        <div className="notch-row" role="alert">
          <p>{notice.error}</p>
          <Button type="button" onClick={reply("dismiss")}>OK</Button>
        </div>
      )}
      {notice.speaking && (
        <div className="notch-row notch-speaking">
          <span className="notch-dot" aria-hidden="true" />
          <span role="status" aria-live="polite">{notice.speaking}</span>
          <Button type="button" variant="ghost" aria-label="Stop speech" onClick={reply("stop_speech")}>
            Stop
          </Button>
        </div>
      )}
    </div>
  );
}
