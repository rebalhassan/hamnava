// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConnectorCard } from "../../bridge/coreCommands";
import { ConnectorsSection } from "./ConnectorsSection";

const commands = vi.hoisted(() => ({
  connectorsList: vi.fn(),
  connectorConnect: vi.fn(),
  connectorCancel: vi.fn(),
  connectorDisconnect: vi.fn(),
  connectorResetPermissions: vi.fn(),
  openHelpLink: vi.fn(),
  setConfig: vi.fn(),
}));
vi.mock("../../bridge/coreCommands", () => commands);

const card = (id: string, name: string, more: Partial<ConnectorCard> = {}): ConnectorCard =>
  ({ id, name, connected: false, needs_sign_in: false, connecting: false, always_allowed: 0, ...more });
let cards: ConnectorCard[];
const change = (id: string, more: Partial<ConnectorCard>): void => {
  cards = cards.map((current) => (current.id === id ? { ...current, ...more } : current));
};
const show = async () => {
  render(<ConnectorsSection><p>Server name</p></ConnectorsSection>);
  await screen.findByRole("button", { name: "Connect Anki" });
};
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => {
  vi.resetAllMocks();
  cards = [card("notion", "Notion"), card("fusion", "Fusion"), card("anki", "Anki")];
  commands.connectorsList.mockImplementation(async () => cards);
  commands.connectorCancel.mockResolvedValue(undefined);
  commands.openHelpLink.mockResolvedValue(undefined);
  commands.connectorConnect.mockImplementation(async (id: string) => change(id, { connected: true }));
  commands.connectorDisconnect.mockImplementation(async (id: string) => change(id, { connected: false }));
  commands.connectorResetPermissions.mockImplementation(async (id: string) => change(id, { always_allowed: 0 }));
});
afterEach(cleanup);

describe("ConnectorsSection", () => {
  it("lists three apps with Connect buttons", async () => {
    await show();
    for (const name of ["Notion", "Fusion", "Anki"]) {
      expect(screen.getByRole("button", { name: `Connect ${name}` })).toBeTruthy();
    }
    expect(screen.getByText("What Hamnava reads from a connected app is sent to the AI model you chose.")).toBeTruthy();
    expect(screen.getByText("Made by the Anki community, not by Anki.")).toBeTruthy();
  });

  it("connects without Save changes", async () => {
    await show();
    press("Connect Notion");
    expect(await screen.findByRole("button", { name: "Disconnect Notion" })).toBeTruthy();
    expect(commands.connectorConnect).toHaveBeenCalledWith("notion");
    expect(commands.setConfig).not.toHaveBeenCalled();
    press("Disconnect Notion");
    expect(await screen.findByRole("button", { name: "Connect Notion" })).toBeTruthy();
  });

  it("can cancel sign-in", async () => {
    let reject: (failure: string) => void = () => {};
    commands.connectorConnect.mockImplementation(() => new Promise((_, no) => { reject = no; }));
    await show();
    press("Connect Notion");
    expect(screen.getByRole("status").textContent).toBe("Finish signing in with your browser.");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Connect Anki" }).disabled).toBe(true);
    press("Cancel");
    expect(commands.connectorCancel).toHaveBeenCalled();
    await act(async () => reject("cancelled"));
    expect(await screen.findByRole("button", { name: "Connect Notion" })).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("can still cancel after leaving the page and coming back", async () => {
    change("notion", { connecting: true });
    commands.connectorCancel.mockImplementation(async () => change("notion", { connecting: false }));
    await show();
    expect(screen.getByRole("status").textContent).toBe("Finish signing in with your browser.");
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Connect Anki" }).disabled).toBe(true);
    press("Cancel");
    expect(await screen.findByRole("button", { name: "Connect Notion" }, { timeout: 3000 })).toBeTruthy();
  });

  it("notices when an attempt started earlier succeeds", async () => {
    change("notion", { connecting: true });
    await show();
    change("notion", { connecting: false, connected: true });
    expect(await screen.findByRole("button", { name: "Disconnect Notion" }, { timeout: 3000 })).toBeTruthy();
  });

  it("shows Fusion steps when it is closed", async () => {
    commands.connectorConnect.mockRejectedValue("not_reachable");
    await show();
    press("Connect Fusion");
    const alert = await screen.findByRole("alert");
    expect(within(alert).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("helps install the Anki add-on", async () => {
    commands.connectorConnect.mockRejectedValue("not_reachable");
    await show();
    press("Connect Anki");
    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Copy 124672614" })).toBeTruthy();
    press("Open the add-on page");
    expect(commands.openHelpLink).toHaveBeenCalledWith("anki_addon");
  });

  it.each([
    ["offline", "Couldn't reach Notion. Check your internet connection."],
    ["denied", "Sign-in wasn't finished. Try again."],
    ["timed_out", "Sign-in wasn't finished. Try again."],
    ["unsupported", "This version of Notion isn't supported yet."],
    ["not_saved", "Couldn't save your sign-in. Is the system keychain unlocked?"],
    ["busy", "Finish connecting the other app first."],
    ["something new", "Couldn't connect Notion. Try again."],
  ])("explains %s", async (failure, text) => {
    commands.connectorConnect.mockRejectedValue(failure);
    await show();
    press("Connect Notion");
    expect((await screen.findByRole("alert")).textContent).toContain(text);
  });

  it("offers Sign in again", async () => {
    change("notion", { connected: true, needs_sign_in: true });
    await show();
    expect(screen.getByRole("button", { name: "Disconnect Notion" })).toBeTruthy();
    press("Sign in again to Notion");
    expect(commands.connectorConnect).toHaveBeenCalledWith("notion");
    await act(async () => {});
  });

  it("resets saved permissions", async () => {
    change("fusion", { connected: true });
    change("notion", { connected: true, always_allowed: 2 });
    await show();
    press("Ask me again before Notion acts");
    expect(commands.connectorResetPermissions).toHaveBeenCalledWith("notion");
    await vi.waitFor(() => expect(screen.queryByRole("button", { name: /Ask me again/ })).toBeNull());
  });

  it("keeps technical words out of the cards", async () => {
    commands.connectorConnect.mockRejectedValue("not_reachable");
    await show();
    press("Connect Anki");
    await screen.findByRole("alert");
    expect(screen.getByRole("list", { name: "Apps" }).textContent).not.toMatch(/\b(OAuth|token|stdio|JSON|MCP|server|tool)\b/);
  });

  it("keeps manual setup under Advanced", async () => {
    await show();
    expect(screen.queryByText("Server name")).toBeNull();
    press("Advanced: add your own MCP server");
    expect(screen.getByText("Server name")).toBeTruthy();
  });

  it("refreshes when the window is focused again", async () => {
    await show();
    change("anki", { connected: true });
    fireEvent.focus(window);
    expect(await screen.findByRole("button", { name: "Disconnect Anki" })).toBeTruthy();
  });

  it("says so when the list cannot be loaded", async () => {
    commands.connectorsList.mockRejectedValue("forbidden");
    render(<ConnectorsSection>x</ConnectorsSection>);
    expect((await screen.findByRole("alert")).textContent).toBe("Your apps couldn't be loaded.");
  });
});
