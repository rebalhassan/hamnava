import { expect, it } from "vitest";
import { rebaseMcpApprovals } from "./Settings";
import type { AppConfig } from "../types/core";

const mcp = (auto: Record<string, string[]>) =>
  ({
    servers: Object.entries(auto).map(([name, auto_tools]) => ({
      name, command: "x", args: [], env_keys: [], enabled_tools: [], auto_tools,
    })),
  }) as unknown as AppConfig["mcp"];

it("keeps a dialog's Always allow that a stale form never touched", () => {
  const base = mcp({ files: [] });
  expect(rebaseMcpApprovals(base, base, mcp({ files: ["read"] }))).toEqual(mcp({ files: ["read"] }));
});

it("keeps what the user changed in the form over the disk copy", () => {
  const base = mcp({ files: ["read"], web: [] });
  const edited = mcp({ files: [], web: [] });
  const disk = mcp({ files: ["read", "write"], web: ["get"] });
  expect(rebaseMcpApprovals(base, edited, disk)).toEqual(mcp({ files: [], web: ["get"] }));
});
