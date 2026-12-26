// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ConfirmCard } from "./ConfirmCard";

it("MCP details show arguments and allow explicit auto approval", () => {
  const onDecide = vi.fn().mockResolvedValue(undefined);
  render(<ConfirmCard actionId="a" summary="Run echo" risk="medium" details={{ server:"fake", tool:"echo", arguments_json:'{"text":"hi"}', label:null, can_always_allow:true }} onDecide={onDecide} />);
  expect(screen.getByText("Use fake · echo?")).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox", { name:"Always allow this tool" }));
  fireEvent.click(screen.getByRole("button", { name:"Approve" }));
  expect(onDecide).toHaveBeenCalledWith("a","approve",true);
});

it("asks computer use once for the session, without a per-tool always-allow", () => {
  const onDecide = vi.fn().mockResolvedValue(undefined);
  render(<ConfirmCard actionId="a1" summary="Drag the file" risk="medium" computerUse onDecide={onDecide} />);
  expect(screen.getByText("Let Hamnava use your computer?")).toBeTruthy();
  expect(screen.queryByRole("checkbox")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Allow this session" }));
  expect(onDecide).toHaveBeenCalledWith("a1", "approve", false);
});

it("never sends always-allow on reject", () => {
  const onDecide = vi.fn().mockResolvedValue(undefined);
  render(<ConfirmCard actionId="a1" summary="Run echo" risk="medium" details={{ server:"fake", tool:"echo", arguments_json:"{}", label:null, can_always_allow:true }} onDecide={onDecide} />);
  fireEvent.click(screen.getByRole("checkbox", { name: "Always allow this tool" }));
  fireEvent.click(screen.getByRole("button", { name: "Reject" }));
  expect(onDecide).toHaveBeenCalledWith("a1", "deny", false);
});

const commands = vi.hoisted(() => ({ confirmAction: vi.fn() }));
vi.mock("../bridge/coreCommands", () => commands);

afterEach(cleanup);
beforeEach(() => {
  vi.resetAllMocks();
  commands.confirmAction.mockResolvedValue(undefined);
});

it("shows what the agent wants to do and how risky it is", () => {
  render(<ConfirmCard actionId="a1" summary="Click Save button" risk="medium" />);
  expect(screen.getByText("Click Save button")).toBeTruthy();
  expect(screen.getByText(/medium/i)).toBeTruthy();
});

it("approving sends the approve decision for that action", () => {
  render(<ConfirmCard actionId="a1" summary="Click Save button" risk="low" />);
  fireEvent.click(screen.getByRole("button", { name: /approve/i }));
  expect(commands.confirmAction).toHaveBeenCalledWith("a1", "approve", false);
});

it("rejecting sends the deny decision for that action", () => {
  render(<ConfirmCard actionId="a1" summary="Click Save button" risk="high" />);
  fireEvent.click(screen.getByRole("button", { name: /reject/i }));
  expect(commands.confirmAction).toHaveBeenCalledWith("a1", "deny", false);
});

it("a decision cannot be sent twice from one card", () => {
  render(<ConfirmCard actionId="a1" summary="Click Save button" risk="low" />);
  const approve = screen.getByRole("button", { name: /approve/i });
  fireEvent.click(approve);
  fireEvent.click(approve);
  fireEvent.click(screen.getByRole("button", { name: /reject/i }));
  expect(commands.confirmAction).toHaveBeenCalledTimes(1);
});

it("names the background worker that asked for the action", () => {
  const worker = { id: "w1", name: "Email to Sam" };
  render(<ConfirmCard actionId="a1" summary="Send the email" risk="medium" worker={worker} />);
  expect(screen.getByText("Email to Sam wants to:")).toBeTruthy();
});

it("shows no worker line when the main agent asks", () => {
  render(<ConfirmCard actionId="a1" summary="Send the email" risk="medium" />);
  expect(screen.queryByText(/wants to:/)).toBeNull();
});

const script = {
  server: "Fusion", tool: "fusion_mcp_execute", arguments_json: '{"script":"cube"}',
  label: "run a script in Fusion that can change your design", can_always_allow: false,
};

it("describes a connector action in plain words and hides the raw request", () => {
  render(<ConfirmCard actionId="1" summary="Run fusion_mcp_execute from Fusion" risk="medium" details={script} />);
  expect(screen.getByRole("heading").textContent)
    .toBe("Hamnava wants to run a script in Fusion that can change your design");
  expect(screen.queryByText(/fusion_mcp_execute/)).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(screen.getByText("Show details").closest("details")?.open).toBe(false);
  expect(screen.getByText('{"script":"cube"}')).toBeTruthy();
});

it("names the worker in the heading of a connector action", () => {
  render(<ConfirmCard actionId="1" summary="Run x" risk="medium" details={script} worker={{ id: "w1", name: "Researcher" }} />);
  expect(screen.getByRole("heading").textContent).toMatch(/^Researcher wants to run a script/);
  expect(screen.queryByText("Researcher wants to:")).toBeNull();
});

it("offers always-allow for a connector action that permits it", () => {
  const onDecide = vi.fn().mockResolvedValue(undefined);
  render(<ConfirmCard actionId="1" summary="Run x" risk="medium" onDecide={onDecide}
    details={{ ...script, server: "Anki", label: "add a card", can_always_allow: true }} />);
  fireEvent.click(screen.getByRole("checkbox", { name: "Always allow this" }));
  fireEvent.click(screen.getByRole("button", { name: "Approve" }));
  expect(onDecide).toHaveBeenCalledWith("1", "approve", true);
});
