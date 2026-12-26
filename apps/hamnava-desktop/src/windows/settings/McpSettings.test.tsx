// @vitest-environment jsdom
import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { McpSettings } from "./McpSettings";
import type { McpConfig } from "../../types/core";
const commands = vi.hoisted(() => ({ mcpInstallPreset:vi.fn().mockResolvedValue({command:"/data/mcp/node/bin/node",entry:"/data/mcp/entry.js"}),mcpSetEnv:vi.fn().mockResolvedValue(undefined),mcpProbeTools:vi.fn().mockResolvedValue([{name:"echo",description:"Echo",usable:true}]),mcpImportJson:vi.fn().mockResolvedValue([{name:"imported",command:"npx",args:[],env_keys:[],enabled_tools:[],auto_tools:[]}]) }));
vi.mock("../../bridge/coreCommands", () => commands);
vi.mock("@tauri-apps/api/path", () => ({ homeDir: vi.fn().mockResolvedValue("/home/me") }));
afterEach(cleanup);
function Harness() { const [config,setConfig] = useState<McpConfig>({servers:[],connectors:[]}); return <><McpSettings config={config} onChange={setConfig} /><output data-testid="config">{JSON.stringify(config)}</output></>; }
it("adding a server writes secrets separately and tools are disabled until enabled", async () => {
  render(<Harness />);
  fireEvent.change(screen.getByLabelText("Server name"),{target:{value:"fake"}});
  fireEvent.change(screen.getByLabelText("Command"),{target:{value:"npx"}});
  fireEvent.change(screen.getByLabelText("Arguments, one per line"),{target:{value:"-y\nserver"}});
  fireEvent.change(screen.getByLabelText("Environment name"),{target:{value:"TOKEN"}});
  fireEvent.change(screen.getByLabelText("Environment value"),{target:{value:"s3cret"}});
  fireEvent.click(screen.getByRole("button",{name:"Add server"}));
  await waitFor(() => expect(screen.getByTestId("config").textContent).toContain('"name":"fake"'));
  expect(commands.mcpSetEnv).toHaveBeenCalledWith("fake",{TOKEN:"s3cret"});
  expect(screen.getByTestId("config").textContent).not.toContain("s3cret");
  fireEvent.click(screen.getByRole("button",{name:"Show tools"}));
  await screen.findByLabelText("Enable echo");
  fireEvent.click(screen.getByLabelText("Enable echo"));
  fireEvent.click(screen.getByLabelText("Always allow echo"));
  expect(screen.getByTestId("config").textContent).toContain('"auto_tools":["echo"]');
  fireEvent.click(screen.getByLabelText("Enable echo"));
  expect(screen.getByTestId("config").textContent).toContain('"auto_tools":[]');
});
it("imports non-secret configuration returned by the backend", async () => {
  render(<Harness />);
  fireEvent.change(screen.getByLabelText("Claude Desktop JSON"),{target:{value:'{"mcpServers":{}}'}});
  fireEvent.click(screen.getByRole("button",{name:"Import JSON"}));
  await waitFor(() => expect(screen.getByTestId("config").textContent).toContain('"name":"imported"'));
});
it("quick add installs the preset, scopes files to home, shows tools disabled, and hides once added", async () => {
  render(<Harness />);
  fireEvent.click(screen.getByRole("button",{name:"Add Files"}));
  await screen.findByLabelText("Enable echo");
  const config = screen.getByTestId("config").textContent ?? "";
  expect(JSON.parse(config).servers[0].command).toBe("/data/mcp/node/bin/node");
  expect(screen.queryByText(/Needs Node.js/)).toBeNull();
  expect(config).toContain('"args":["/data/mcp/entry.js","/home/me"]');
  expect(config).toContain('"enabled_tools":[]');
  expect(screen.queryByRole("button",{name:"Add Files"})).toBeNull();
  expect(screen.getByRole("button",{name:"Add Web fetch"})).toBeTruthy();
});
it("quick add of three.js bridges to its endpoint with only the canvas lookups on", async () => {
  render(<Harness />);
  fireEvent.click(screen.getByRole("button",{name:"Add three.js guides"}));
  await screen.findByLabelText("Enable echo");
  const server = JSON.parse(screen.getByTestId("config").textContent ?? "").servers[0];
  expect(server.args).toEqual(["/data/mcp/entry.js","https://threejsresources.com/api/mcp"]);
  expect(server.enabled_tools).toEqual(["threejs_get_code_snippet","threejs_search_guides"]);
  expect(server.auto_tools).toEqual([]);
});
it("shows the backend's reason when a quick add fails to start", async () => {
  commands.mcpProbeTools.mockRejectedValueOnce({InvalidInput:"The server took too long to start."});
  render(<Harness />);
  fireEvent.click(screen.getByRole("button",{name:"Add Web fetch"}));
  expect((await screen.findByRole("alert")).textContent).toBe("The server took too long to start.");
});
