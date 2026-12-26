// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApprovalsSection } from "./ApprovalsSection";
import type { AppConfig } from "../../types/core";

vi.mock("./FindOnScreenModel", () => ({ FindOnScreenModel: () => null }));

const base = {
  approvals: { builtin_auto: ["click"], builtin_ask: [], builtin_never: [] },
  mcp: {
    servers: [
      { name: "files", command: "x", args: [], env_keys: [], enabled_tools: ["read"], auto_tools: ["read"] },
    ],
  },
} as unknown as AppConfig;

afterEach(cleanup);

describe("ApprovalsSection", () => {
  it("no longer lists per-tool permissions", () => {
    render(<ApprovalsSection config={base} onChange={vi.fn()} />);
    expect(screen.queryByRole("combobox")).toBeNull();
  });
  it("revokes an MCP approval without disabling the tool", async () => {
    const onChange = vi.fn();
    render(<ApprovalsSection config={base} onChange={onChange} />);
    fireEvent.click(await screen.findByRole("button", { name: "Revoke files · read" }));
    const server = onChange.mock.calls[0][0].mcp.servers[0];
    expect(server.auto_tools).toEqual([]);
    expect(server.enabled_tools).toEqual(["read"]);
  });
});
