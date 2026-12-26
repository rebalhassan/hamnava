// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { VoiceOutputSettings } from "./VoiceOutputSettings";
const api = vi.hoisted(() => ({ speechError: () => "Couldn't update voice output. Check setup and try again.", ttsStatus: vi.fn(), ttsSetKey: vi.fn(), ttsDeleteKey: vi.fn(), ttsAcknowledgeDisclosure: vi.fn(), ttsSetPreferences: vi.fn(), ttsVoicesRefresh: vi.fn(), ttsVoicesLoadMore: vi.fn(), ttsPreview: vi.fn(), ttsStop: vi.fn(), onSpeechEvent: vi.fn() }));
vi.mock("../bridge/ttsCommands", () => api);
const account = vi.hoisted(() => ({ onCreditsChanged: vi.fn() }));
vi.mock("../bridge/accountCommands", () => account);
const ready = () => ({ config: { enabled: true, voice_id: "voice_1", disclosure_acknowledged: true }, keyPresent: true, keystoreAvailable: true, setupHint: null, active: null, credits: false });
beforeEach(() => { vi.resetAllMocks(); account.onCreditsChanged.mockResolvedValue(() => { }); api.ttsStatus.mockResolvedValue(ready()); api.onSpeechEvent.mockResolvedValue(() => { }); api.ttsVoicesRefresh.mockResolvedValue({ voices: [{ voiceId: "voice_1", name: "<img src=x onerror=alert(1)>" }], hasMore: true, limitReached: false }); api.ttsSetPreferences.mockResolvedValue(undefined); api.ttsPreview.mockResolvedValue(1); api.ttsSetKey.mockResolvedValue(undefined); api.ttsAcknowledgeDisclosure.mockResolvedValue(undefined); }); afterEach(cleanup);
async function open() { render(<VoiceOutputSettings />); await waitFor(() => expect((screen.getByRole("button", { name: "Refresh voices" }) as HTMLButtonElement).disabled).toBe(false)); }
it("opening settings never fetches voices or synthesizes", async () => { await open(); expect(api.ttsVoicesRefresh).not.toHaveBeenCalled(); expect(api.ttsPreview).not.toHaveBeenCalled(); expect((screen.getByRole("checkbox", { name: /automatic speech/i }) as HTMLInputElement).checked).toBe(true); });
it("explicit refresh loads plain-text choices and selection never previews", async () => { await open(); fireEvent.click(screen.getByRole("button", { name: "Refresh voices" })); await screen.findByRole("option", { name: "<img src=x onerror=alert(1)>" }); expect(document.querySelector("img")).toBeNull(); fireEvent.change(screen.getByLabelText("Voice"), { target: { value: "voice_1" } }); await waitFor(() => expect(api.ttsSetPreferences).toHaveBeenCalled()); expect(api.ttsPreview).not.toHaveBeenCalled(); });
it("saving a key clears the password and old consent/voice", async () => { await open(); api.ttsStatus.mockResolvedValue({ ...ready(), config: { enabled: true, voice_id: null, disclosure_acknowledged: false } }); fireEvent.change(screen.getByLabelText("ElevenLabs API key"), { target: { value: "entered-key" } }); fireEvent.click(screen.getByRole("button", { name: "Save key" })); await waitFor(() => expect((screen.getByLabelText("ElevenLabs API key") as HTMLInputElement).value).toBe("")); expect((screen.getByRole("checkbox", { name: "Enable cloud speech" }) as HTMLInputElement).checked).toBe(false); expect(api.ttsPreview).not.toHaveBeenCalled(); });
it("failed key writes still clear the password", async () => { await open(); api.ttsSetKey.mockRejectedValue(new Error("raw secret details")); fireEvent.change(screen.getByLabelText("ElevenLabs API key"), { target: { value: "entered-key" } }); fireEvent.click(screen.getByRole("button", { name: "Save key" })); await waitFor(() => expect((screen.getByLabelText("ElevenLabs API key") as HTMLInputElement).value).toBe("")); expect(screen.queryByText(/raw secret/)).toBeNull(); });
it("rapid preview has one call and rejection allows retry", async () => { await open(); let reject!: (v: unknown) => void; api.ttsPreview.mockReturnValue(new Promise((_, r) => { reject = r; })); const button = screen.getByRole("button", { name: "Preview" }); fireEvent.click(button); fireEvent.click(button); expect(api.ttsPreview).toHaveBeenCalledTimes(1); await act(async () => reject({ code: "device", message: "Device unavailable." })); await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false)); api.ttsPreview.mockResolvedValue(2); fireEvent.click(button); await waitFor(() => expect(api.ttsPreview).toHaveBeenCalledTimes(2)); });
it("admitted preview stays blocked until native terminal metadata", async () => {
  await open(); api.ttsPreview.mockImplementation(async () => { api.ttsStatus.mockResolvedValue({ ...ready(), active: { generation: 1, state: "preparing", owner: { kind: "preview" } } }); return 1; });
  const button = screen.getByRole("button", { name: "Preview" }); fireEvent.click(button); await screen.findByText("Preparing speech"); expect((button as HTMLButtonElement).disabled).toBe(true); fireEvent.click(button); expect(api.ttsPreview).toHaveBeenCalledTimes(1);
});
it("lost preparing event cannot unblock Preview behind an older pending status read", async () => {
  let resolve!:(value:unknown)=>void;
  api.ttsStatus.mockReset(); api.ttsStatus.mockResolvedValueOnce(ready()); api.ttsStatus.mockReturnValueOnce(new Promise(r=>{resolve=r;})); api.ttsStatus.mockResolvedValue(ready());
  await open(); await waitFor(()=>expect(api.ttsStatus).toHaveBeenCalledTimes(2));
  const button=screen.getByRole("button",{name:"Preview"}); await act(async()=>fireEvent.click(button));
  const disabled=(button as HTMLButtonElement).disabled;
  await act(async()=>resolve(ready()));
  expect(disabled).toBe(true);
});
it("load-more failures preserve existing choices", async () => { await open(); fireEvent.click(screen.getByRole("button", { name: "Refresh voices" })); await screen.findByRole("option", { name: "<img src=x onerror=alert(1)>" }); api.ttsVoicesLoadMore.mockRejectedValue(new Error("raw body")); fireEvent.click(screen.getByRole("button", { name: "Load more" })); await waitFor(() => expect(api.ttsVoicesLoadMore).toHaveBeenCalled()); expect(screen.getByRole("option", { name: "<img src=x onerror=alert(1)>" })).toBeTruthy(); });
it("stale catalogue responses cannot restore an old account", async () => {
  await open(); let resolve!: (value: unknown) => void; api.ttsVoicesRefresh.mockReturnValue(new Promise(r => { resolve = r; })); fireEvent.click(screen.getByRole("button", { name: "Refresh voices" }));
  api.ttsStatus.mockResolvedValue({ ...ready(), config: { enabled: true, voice_id: null, disclosure_acknowledged: false } });
  fireEvent.change(screen.getByLabelText("ElevenLabs API key"), { target: { value: "new-key" } }); fireEvent.click(screen.getByRole("button", { name: "Save key" }));
  await waitFor(() => expect((screen.getByRole("checkbox", { name: "Enable cloud speech" }) as HTMLInputElement).checked).toBe(false));
  await act(async () => resolve({ voices: [{ voiceId: "old", name: "Old account" }], hasMore: false, limitReached: false }));
  expect(screen.queryByRole("option", { name: "Old account" })).toBeNull();
});
it("consent is independent and only explicit refresh fetches metadata", async () => {
  api.ttsStatus.mockResolvedValue({ ...ready(), config: { enabled: true, voice_id: null, disclosure_acknowledged: false } });
  render(<VoiceOutputSettings />); await waitFor(() => expect((screen.getByRole("checkbox", { name: "Enable cloud speech" }) as HTMLInputElement).disabled).toBe(false));
  expect((screen.getByRole("button", { name: "Refresh voices" }) as HTMLButtonElement).disabled).toBe(true);
  api.ttsStatus.mockResolvedValue({ ...ready(), config: { enabled: true, voice_id: null, disclosure_acknowledged: true } });
  fireEvent.click(screen.getByRole("checkbox", { name: "Enable cloud speech" })); await waitFor(() => expect(api.ttsAcknowledgeDisclosure).toHaveBeenCalledWith(true));
  await waitFor(() => expect((screen.getByRole("button", { name: "Refresh voices" }) as HTMLButtonElement).disabled).toBe(false)); expect(api.ttsVoicesRefresh).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Refresh voices" })); await screen.findByRole("option", { name: "<img src=x onerror=alert(1)>" }); expect((screen.getByLabelText("Voice") as HTMLSelectElement).value).toBe(""); expect(api.ttsPreview).not.toHaveBeenCalled();
});
it("catalogue can load while automatic output is disabled, preview cannot", async () => { api.ttsStatus.mockResolvedValue({ ...ready(), config: { ...ready().config, enabled: false } }); await open(); expect((screen.getByRole("button", { name: "Preview" }) as HTMLButtonElement).disabled).toBe(true); fireEvent.click(screen.getByRole("button", { name: "Refresh voices" })); await waitFor(() => expect(api.ttsVoicesRefresh).toHaveBeenCalledTimes(1)); });
it("under credits the key field and voice picker are replaced by a credits notice", async () => {
  api.ttsStatus.mockResolvedValue({ ...ready(), config: { enabled: false, voice_id: null, disclosure_acknowledged: false }, keyPresent: false, credits: true });
  render(<VoiceOutputSettings />);
  await screen.findByText("Voice: on, using starter credits");
  expect(screen.queryByLabelText("ElevenLabs API key")).toBeNull();
  expect(screen.queryByLabelText("Voice")).toBeNull();
  expect(screen.queryByRole("checkbox", { name: "Enable cloud speech" })).toBeNull();
});
it("a credits-changed event re-reads speech status", async () => {
  let notify!: () => void;
  account.onCreditsChanged.mockImplementation(async (cb: () => void) => { notify = cb; return () => { }; });
  api.ttsStatus.mockResolvedValue({ ...ready(), credits: true });
  render(<VoiceOutputSettings />);
  await screen.findByText("Voice: on, using starter credits");
  await waitFor(() => expect(account.onCreditsChanged).toHaveBeenCalled());
  api.ttsStatus.mockResolvedValue(ready());
  await act(async () => notify());
  await screen.findByLabelText("ElevenLabs API key");
  expect(screen.queryByText("Voice: on, using starter credits")).toBeNull();
});
