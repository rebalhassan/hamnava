import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface AccountView {
  configured: boolean;
  email: string | null;
  credits_enabled: boolean;
}

export const accountStatus = () => invoke<AccountView>("account_status");
/** Runs the Cloudflare check in the user's browser; resolves with its token. */
export const accountBrowserCheck = (siteKey: string) =>
  invoke<string>("account_browser_check", { siteKey });
export const accountSendCode = (email: string, captchaToken: string) =>
  invoke<void>("account_send_code", { email, captchaToken });
export const accountVerifyCode = (email: string, code: string) =>
  invoke<void>("account_verify_code", { email, code });
export const accountSignOut = () => invoke<void>("account_sign_out");
export const creditsEnable = () => invoke<number>("credits_enable");
export const creditsDisable = () => invoke<void>("credits_disable");
export const creditsBalance = () => invoke<number>("credits_balance");
/** Native turned credits on or off (toggle or sign-out); re-read state. */
export const onCreditsChanged = (handler: () => void): Promise<UnlistenFn> =>
  listen("credits-changed", () => handler());
