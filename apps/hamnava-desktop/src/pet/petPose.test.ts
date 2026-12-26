import { expect, it } from "vitest";
import { petPose } from "./petPose";

it.each([
  ["idle", "idle"], ["preparing", "thinking"], ["inferring", "thinking"],
  ["responding", "thinking"], ["listening", "listening"], ["transcribing", "thinking"],
  [{ agent: "planning" }, "thinking"], [{ agent: "observing" }, "working"],
  [{ agent: "executing" }, "working"], [{ agent: "awaiting_confirm" }, "idle"],
  [{ agent: "awaiting_answer" }, "idle"], [{ agent: "paused" }, "idle"],
  [{ agent: "done" }, "idle"], [{ agent: "unknown" }, "idle"],
] as const)("maps actor state %j to %s", (state, pose) => {
  expect(petPose(state, "idle", "idle")).toBe(pose);
});

it("prioritizes live recording, then playback, then transcription over actor activity", () => {
  expect(petPose({ agent: "executing" }, "recording", "speaking")).toBe("listening");
  expect(petPose({ agent: "planning" }, "idle", "speaking")).toBe("speaking");
  expect(petPose("idle", "transcribing", "idle")).toBe("thinking");
  expect(petPose("idle", "idle", "preparing")).toBe("idle");
});
