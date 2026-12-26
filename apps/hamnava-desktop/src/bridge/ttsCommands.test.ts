import { expect, it } from "vitest";
import { speechError } from "./ttsCommands";

it("distinguishes account and plan rejection without echoing provider messages", () => {
  expect(speechError({ code: "account_restricted", message: "SECRET_PROVIDER_BODY" })).toContain("account or abuse policy");
  expect(speechError({ code: "plan_required", message: "SECRET_PROVIDER_BODY" })).toContain("paid plan");
  expect(speechError({ code: "unknown_SECRET_PROVIDER_BODY", message: "SECRET_PROVIDER_BODY" })).not.toContain("SECRET_PROVIDER_BODY");
});
