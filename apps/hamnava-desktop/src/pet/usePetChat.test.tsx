// @vitest-environment jsdom
import { act, renderHook, waitFor, cleanup } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { usePetChat } from "./usePetChat";
import type { CoreEvent } from "../types/core";
const commands = vi.hoisted(() => ({
  petConfig: vi.fn(),
  disclosureStatus: vi.fn(),
  submitPrompt: vi.fn(),
  acknowledgeDisclosure: vi.fn(),
  abortSession: vi.fn(),
  petSnipClear: vi.fn(),
  renderMarkdown: vi.fn(),
  userComposing: vi.fn(),
}));
const speech = vi.hoisted(() => ({ ttsNewPromptAttempt: vi.fn() }));
vi.mock("../bridge/ttsCommands", () => speech);
vi.mock("../bridge/coreCommands", () => commands);
const events = vi.hoisted(() => ({ listener:null as null | ((event:CoreEvent)=>void),onCoreEvent:vi.fn() }));
vi.mock("../bridge/coreEvents", () => ({ onCoreEvent:events.onCoreEvent }));

afterEach(cleanup);
beforeEach(() => {
  vi.resetAllMocks();
  speech.ttsNewPromptAttempt.mockResolvedValue(undefined);
  commands.petConfig.mockResolvedValue({ active: "ollama", sprite: 96 });
  commands.disclosureStatus.mockResolvedValue(false);
  commands.submitPrompt.mockResolvedValue(undefined);
  commands.abortSession.mockResolvedValue(undefined);
  commands.petSnipClear.mockResolvedValue(undefined);
  commands.renderMarkdown.mockImplementation(async (text:string) => `<p>${text}</p>`);
  events.listener = null;
  events.onCoreEvent.mockImplementation(async (listener:(event:CoreEvent)=>void) => { events.listener=listener; return () => {events.listener=null;}; });
});

function emit(event:CoreEvent):void { act(() => { events.listener?.(event); }); }

it("agent final text and completion replace the thinking bubble and permit another send",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("echo hi"); });
  emit({TextDelta:{text:"Echo: hi"}});
  emit({ResponseComplete:{message_id:"agent-1",usage:null}});
  await waitFor(() => expect(result.current.reply?.html).toBe("<p>Echo: hi</p>"));
  expect(result.current.busy).toBe(false);
  await act(async () => { expect(await result.current.send("next task")).toBe("submitted"); });
  emit({StateChanged:{from:{agent:"done"},to:"idle"}});
  expect(result.current.busy).toBe(true);
  expect(result.current.error).toBeNull();
});

it("agent failure removes an empty thinking placeholder and shows the error",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  emit({Failed:{correlation_id:"failure",kind:"refused",user_message:"Agent stopped after repeated failures."}});
  expect(result.current.busy).toBe(false);
  expect(result.current.reply).toBeNull();
  expect(result.current.error).toContain("repeated failures");
});

it("an agent returning to idle without a terminal event fails visibly instead of staying busy",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  emit({StateChanged:{from:"streaming_response",to:{agent:"planning"}}});
  emit({StateChanged:{from:{agent:"done"},to:"idle"}});
  expect(result.current.busy).toBe(false);
  expect(result.current.reply).toBeNull();
  expect(result.current.error).toContain("without a response");
});

it("an empty terminal response cannot leave the ellipsis visible",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  emit({ResponseComplete:{message_id:"empty",usage:null}});
  expect(result.current.reply).toBeNull();
  expect(result.current.busy).toBe(false);
  expect(result.current.error).toContain("without a response");
});

it("awaiting a question answer keeps the run active until the final response",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("ask me a question"); });
  emit({QuestionAsked:{action_id:"question",question:"Which colour?"}});
  emit({StateChanged:{from:{agent:"planning"},to:{agent:"awaiting_answer"}}});
  expect(result.current.busy).toBe(true);
  emit({TextDelta:{text:"You said blue."}});
  emit({ResponseComplete:{message_id:"answered",usage:null}});
  await waitFor(() => expect(result.current.reply?.text).toBe("You said blue."));
  expect(result.current.busy).toBe(false);
});

it("a failed stream retains nonempty partial text",async () => {
  const {result} = renderHook(usePetChat);
  await act(async () => { await result.current.send("task"); });
  emit({TextDelta:{text:"Partial reply"}});
  emit({Failed:{correlation_id:"failure",kind:"network",user_message:"Disconnected"}});
  expect(result.current.reply?.text).toBe("Partial reply");
  expect(result.current.busy).toBe(false);
});

it("new prompt attempts stop speech before disclosure without blocking text on speech failure", async () => {
  const trace: string[] = [];
  speech.ttsNewPromptAttempt.mockImplementation(async () => { trace.push("stop speech"); throw new Error("speech unavailable"); });
  commands.petConfig.mockResolvedValue({ active: "anthropic", sprite: 96 });
  commands.disclosureStatus.mockImplementation(async () => { trace.push("disclosure"); return false; });
  const { result } = renderHook(usePetChat);
  let outcome: unknown;
  await act(async () => { outcome = await result.current.send("reviewed input"); });
  expect(outcome).toBe("disclosure"); expect(trace).toEqual(["stop speech", "disclosure"]);
  expect(commands.submitPrompt).not.toHaveBeenCalled();
});

it("even a later rejected empty attempt stops speech", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { expect(await result.current.send("   ")).toBe("rejected"); });
  expect(speech.ttsNewPromptAttempt).toHaveBeenCalledTimes(1);
});

it("returns submitted only after successful enqueue", async () => {
  const { result } = renderHook(usePetChat);
  let outcome: unknown;
  await act(async () => {
    outcome = await result.current.send("hello");
  });
  expect(outcome).toBe("submitted");
  expect(commands.submitPrompt).toHaveBeenCalledTimes(1);
});

it("synchronously rejects duplicate sends before config resolves", async () => {
  let resolve!: (value: { active: string }) => void;
  commands.petConfig.mockReturnValue(
    new Promise((r) => {
      resolve = r;
    }),
  );
  const { result } = renderHook(usePetChat);
  // Only the reads a send makes are under test, not the mount-time one.
  commands.petConfig.mockClear();
  await act(async () => {
    const first = result.current.send("hello");
    const second = result.current.send("hello");
    resolve({ active: "ollama" });
    await Promise.all([first, second]);
  });
  expect(commands.petConfig).toHaveBeenCalledTimes(1);
  expect(commands.submitPrompt).toHaveBeenCalledTimes(1);
});

it("rejects transport failures and retains the pending snip", async () => {
  commands.submitPrompt.mockRejectedValue(new Error("offline"));
  const { result } = renderHook(usePetChat);
  act(() => result.current.attachSnip("fixture-thumb"));
  let outcome: unknown;
  await act(async () => {
    outcome = await result.current.send("hello");
  });
  await waitFor(() => expect(result.current.busy).toBe(false));
  expect(outcome).toBe("rejected");
  expect(result.current.snip).toBe("fixture-thumb");
  expect(result.current.reply).toBeNull();
});

it("re-gates consent when the provider changed before confirmation", async () => {
  commands.petConfig.mockResolvedValue({ active: "anthropic", sprite: 96 });
  const { result } = renderHook(usePetChat);
  await act(async () => {
    await result.current.send("reviewed");
  });
  expect(result.current.pendingDisclosure?.provider).toBe("anthropic");
  commands.petConfig.mockResolvedValue({
    active: "open_ai_compat",
    sprite: 96,
  });
  await act(async () => {
    await result.current.confirmDisclosure();
  });
  expect(commands.submitPrompt).not.toHaveBeenCalled();
  expect(result.current.pendingDisclosure?.provider).toBe("open_ai_compat");
});

it("clear invalidates a pending async configuration read", async () => {
  let resolve!: (value: { active: string }) => void;
  commands.petConfig.mockReturnValue(
    new Promise((r) => {
      resolve = r;
    }),
  );
  const { result } = renderHook(usePetChat);
  await act(async () => {
    const sending = result.current.send("hello");
    result.current.clear();
    resolve({ active: "ollama" });
    await sending;
  });
  expect(commands.submitPrompt).not.toHaveBeenCalled();
});

it("stop retains partial text, ignores late chunks and blocks sending until idle", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("stream"); });
  emit({ StateChanged: { from: "idle", to: "inferring" } });
  emit({ TextDelta: { text: "Partial answer" } });
  expect(result.current.canStop).toBe(true);
  await act(async () => { await result.current.stop(); });
  expect(commands.abortSession).toHaveBeenCalledTimes(1);
  expect(result.current.reply?.text).toBe("Partial answer");
  expect(result.current.busy).toBe(true);
  expect(result.current.canStop).toBe(false);
  emit({ TextDelta: { text: " LATE" } });
  emit({ ResponseComplete: { message_id: "old", usage: null } });
  await act(async () => { expect(await result.current.send("too soon")).toBe("rejected"); });
  expect(result.current.reply?.text).toBe("Partial answer");
  emit({ StateChanged: { from: "inferring", to: "idle" } });
  expect(result.current.busy).toBe(false);
  await act(async () => { expect(await result.current.send("next")).toBe("submitted"); });
});

it("a global abort returning normal chat to idle retains partial text", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("stream"); });
  emit({ StateChanged: { from: "idle", to: "inferring" } });
  emit({ TextDelta: { text: "Partial" } });
  emit({ StateChanged: { from: "inferring", to: "idle" } });
  expect(result.current.reply?.text).toBe("Partial");
  expect(result.current.busy).toBe(false);
  expect(result.current.canStop).toBe(false);
  emit({ TextDelta: { text: " LATE" } });
  expect(result.current.reply?.text).toBe("Partial");
});

it("stopping an empty agent run removes the placeholder and tolerates repeated stops", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("ask"); });
  emit({ StateChanged: { from: "idle", to: { agent: "awaiting_answer" } } });
  await act(async () => { await Promise.all([result.current.stop(), result.current.stop()]); });
  expect(commands.abortSession).toHaveBeenCalledTimes(1);
  expect(result.current.reply).toBeNull();
  emit({ Failed: { correlation_id: "aborted", kind: "refused", user_message: "Agent run was stopped." } });
  expect(result.current.busy).toBe(true);
  emit({ StateChanged: { from: { agent: "awaiting_answer" }, to: "idle" } });
  expect(result.current.busy).toBe(false);
  expect(result.current.error).toBeNull();
});

it("stop failure preserves the active response and allows another cancellation attempt", async () => {
  commands.abortSession.mockRejectedValueOnce(new Error("bridge unavailable"));
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("stream"); });
  await act(async () => { await result.current.stop(); });
  expect(result.current.busy).toBe(true);
  expect(result.current.canStop).toBe(true);
  expect(result.current.error).toContain("stop");
  emit({ TextDelta: { text: "Still running" } });
  expect(result.current.reply?.text).toBe("Still running");
  await act(async () => { await result.current.stop(); });
  expect(commands.abortSession).toHaveBeenCalledTimes(2);
});

it("a rejected stop replays progress received while cancellation was pending", async () => {
  let reject!: (error: Error) => void;
  commands.abortSession.mockReturnValue(new Promise((_resolve, fail) => { reject = fail; }));
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("stream"); });
  emit({ TextDelta: { text: "Before" } });
  let stopping!: Promise<void>;
  act(() => { stopping = result.current.stop(); });
  emit({ TextDelta: { text: " during pending stop" } });
  await act(async () => { reject(new Error("bridge unavailable")); await stopping; });
  expect(result.current.reply?.text).toBe("Before during pending stop");
  expect(result.current.canStop).toBe(true);
});

it("a stale idle cannot cancel a freshly accepted normal request", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("new"); });
  emit({ StateChanged: { from: "inferring", to: "idle" } });
  expect(result.current.busy).toBe(true);
  expect(result.current.canStop).toBe(true);
});

it("every request goes through the one agent route, unchanged", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("move this to my desktop"); });
  expect(commands.submitPrompt.mock.calls[0][0]).toBe("move this to my desktop");
  expect(commands.submitPrompt.mock.calls[0][2]).toBe(true);
});

it("shows what the agent says it is doing until the final answer arrives", async () => {
  const { result } = renderHook(usePetChat);
  await act(async () => { await result.current.send("move it"); });
  emit({ AgentSaid: { text: "I'll drag the file onto your desktop." } });
  expect(result.current.reply?.text).toBe("I'll drag the file onto your desktop.");
  emit({ TextDelta: { text: "File moved. Task done." } });
  emit({ ResponseComplete: { message_id: "m", usage: null } });
  expect(result.current.reply?.text).toBe("File moved. Task done.");
});
