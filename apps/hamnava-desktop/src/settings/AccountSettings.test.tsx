// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AccountSettings } from "./AccountSettings";

const api = vi.hoisted(() => ({
  accountStatus: vi.fn(), accountSendCode: vi.fn(), accountVerifyCode: vi.fn(), accountSignOut: vi.fn(),
  creditsEnable: vi.fn(), creditsDisable: vi.fn(), creditsBalance: vi.fn(), onCreditsChanged: vi.fn(),
}));
vi.mock("../bridge/accountCommands", () => api);
vi.mock("./Turnstile", () => ({ Turnstile: ({ onToken }: { onToken: (t: string) => void }) => <button type="button" onClick={() => onToken("captcha-ok")}>Solve captcha</button> }));

it("does not load captcha or sign-in controls in an unconfigured build", async () => {
  api.accountStatus.mockResolvedValue({ configured: false, email: null, credits_enabled: false });
  render(<AccountSettings onChange={() => {}} />);
  await screen.findByText("Starter credits aren't available in this build.");
  expect(screen.queryByLabelText("Email")).toBeNull();
  expect(screen.queryByRole("button", { name: "Solve captcha" })).toBeNull();
});

it("changing the email invalidates the emailed code form", async () => {
  api.accountStatus.mockResolvedValue(signedOut);
  api.accountSendCode.mockResolvedValue(undefined);
  render(<AccountSettings onChange={() => {}} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "first@example.com" } });
  fireEvent.click(screen.getByRole("button", { name: "Solve captcha" }));
  fireEvent.click(screen.getByRole("button", { name: "Email me a code" }));
  await screen.findByLabelText("Code");
  fireEvent.change(screen.getByLabelText("Email"), { target: { value: "second@example.com" } });
  expect(screen.queryByLabelText("Code")).toBeNull();
});

it("only known native errors are displayed", async () => {
  api.accountStatus.mockResolvedValue(signedOut);
  api.accountSendCode.mockRejectedValue({ InvalidInput: "<b>raw server text</b>" });
  render(<AccountSettings onChange={() => {}} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.click(screen.getByRole("button", { name: "Solve captcha" }));
  fireEvent.click(screen.getByRole("button", { name: "Email me a code" }));
  await screen.findByText("Something went wrong. Try again.");
  expect(screen.queryByText(/raw server/)).toBeNull();
});

const signedOut = { configured: true, email: null, credits_enabled: false };
const signedIn = { configured: true, email: "me@example.com", credits_enabled: false };
beforeEach(() => { vi.resetAllMocks(); api.creditsBalance.mockResolvedValue(500000); api.onCreditsChanged.mockResolvedValue(() => {}); });
afterEach(cleanup);

it("the credits toggle is disabled until sign-in", async () => {
  api.accountStatus.mockResolvedValue(signedOut);
  render(<AccountSettings onChange={() => {}} />);
  const toggle = await screen.findByRole("checkbox", { name: "Use starter credits" });
  expect((toggle as HTMLInputElement).disabled).toBe(true);
});

it("sends a code only after the captcha, then verifies it", async () => {
  api.accountStatus.mockResolvedValue(signedOut);
  api.accountSendCode.mockResolvedValue(undefined);
  api.accountVerifyCode.mockImplementation(async () => { api.accountStatus.mockResolvedValue(signedIn); });
  render(<AccountSettings onChange={() => {}} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  const send = screen.getByRole("button", { name: "Email me a code" });
  expect((send as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Solve captcha" }));
  fireEvent.click(send);
  await waitFor(() => expect(api.accountSendCode).toHaveBeenCalledWith("me@example.com", "captcha-ok"));
  fireEvent.change(await screen.findByLabelText("Code"), { target: { value: "123456" } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  await screen.findByText("me@example.com");
});

it("turning credits on needs no dialog and calls creditsEnable once", async () => {
  api.accountStatus.mockResolvedValue(signedIn);
  api.creditsBalance.mockResolvedValue(2_000_000);
  api.creditsEnable.mockImplementation(async () => { api.accountStatus.mockResolvedValue({ ...signedIn, credits_enabled: true }); return 2_000_000; });
  render(<AccountSettings onChange={() => {}} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "Use starter credits" }));
  await waitFor(() => expect(api.creditsEnable).toHaveBeenCalledTimes(1));
  expect(api.creditsEnable).toHaveBeenCalledWith();
  expect(screen.queryByRole("alertdialog")).toBeNull();
  await screen.findByText("$2.00 left");
  expect(((await screen.findByRole("checkbox", { name: "Use starter credits" })) as HTMLInputElement).checked).toBe(true);
});

it("a credits-changed event reloads the account view", async () => {
  let notify!: () => void;
  api.onCreditsChanged.mockImplementation(async (cb: () => void) => { notify = cb; return () => {}; });
  api.accountStatus.mockResolvedValue({ ...signedIn, credits_enabled: true });
  const onChange = vi.fn();
  render(<AccountSettings onChange={onChange} />);
  await waitFor(() => expect(((screen.getByRole("checkbox", { name: "Use starter credits" })) as HTMLInputElement).checked).toBe(true));
  await waitFor(() => expect(api.onCreditsChanged).toHaveBeenCalled());
  api.accountStatus.mockResolvedValue(signedOut);
  notify();
  await waitFor(() => expect(((screen.getByRole("checkbox", { name: "Use starter credits" })) as HTMLInputElement).checked).toBe(false));
  await waitFor(() => expect(onChange).toHaveBeenCalledTimes(2));
});

it("shows the balance in dollars and signing out reports a change", async () => {
  api.accountStatus.mockResolvedValueOnce({ ...signedIn, credits_enabled: true }).mockResolvedValue(signedOut);
  api.accountSignOut.mockResolvedValue(undefined);
  const onChange = vi.fn();
  render(<AccountSettings onChange={onChange} />);
  await screen.findByText("$0.50 left");
  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await waitFor(() => expect(onChange).toHaveBeenCalled());
  expect(((await screen.findByRole("checkbox", { name: "Use starter credits" })) as HTMLInputElement).checked).toBe(false);
});

it("server error text is never shown raw", async () => {
  api.accountStatus.mockResolvedValue(signedOut);
  api.accountSendCode.mockRejectedValue("<b>raw</b>");
  render(<AccountSettings onChange={() => {}} />);
  fireEvent.change(await screen.findByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.click(screen.getByRole("button", { name: "Solve captcha" }));
  fireEvent.click(screen.getByRole("button", { name: "Email me a code" }));
  await screen.findByText("Something went wrong. Try again.");
  expect(screen.queryByText(/raw/)).toBeNull();
});
