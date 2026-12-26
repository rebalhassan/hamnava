import { describe, expect, it } from "vitest";
import {
  AUTO_SEND_CONFIDENCE,
  canRecordVoice,
  canSubmitDraft,
  shouldAutoSend,
  type DraftPolicy,
} from "./voiceDraft";
const ready: DraftPolicy = {
  text: "hello",
  phase: "heard",
  busy: false,
  snipping: false,
  disclosure: false,
  composing: false,
  submitting: false,
};

describe("review before send", () => {
  it("submits reviewed text only", () =>
    expect(canSubmitDraft(ready)).toBe(true));
  it.each([
    "busy",
    "snipping",
    "disclosure",
    "composing",
    "submitting",
  ] as const)("blocks %s", (flag) =>
    expect(canSubmitDraft({ ...ready, [flag]: true })).toBe(false),
  );
  it.each(["recording", "transcribing"] as const)("blocks %s", (phase) =>
    expect(canSubmitDraft({ ...ready, phase })).toBe(false),
  );
  it("blocks an empty draft", () =>
    expect(canSubmitDraft({ ...ready, text: " \t " })).toBe(false));
  it("can dictate into an empty idle input", () =>
    expect(canRecordVoice({ ...ready, phase: "idle", text: "" })).toBe(true));
  it("never overwrites an existing draft", () =>
    expect(canRecordVoice(ready)).toBe(false));
});

describe("shouldAutoSend", () => {
  it("sends at or above the threshold", () => {
    expect(shouldAutoSend(AUTO_SEND_CONFIDENCE)).toBe(true);
    expect(shouldAutoSend(0.93)).toBe(true);
  });
  it("holds low or invalid confidence", () => {
    expect(shouldAutoSend(0.59)).toBe(false);
    expect(shouldAutoSend(Number.NaN)).toBe(false);
  });
});
