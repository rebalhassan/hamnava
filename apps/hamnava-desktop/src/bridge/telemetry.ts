import { invoke } from "@tauri-apps/api/core";

export interface TelemetryStatus {
  /** Whether this build can send reports at all. */
  available: boolean;
  enabled: boolean;
}

export const telemetryStatus = () => invoke<TelemetryStatus>("telemetry_status");
export const telemetrySetEnabled = (enabled: boolean) =>
  invoke<void>("telemetry_set_enabled", { enabled });

const MAX_FRAMES = 5;

/** Which kind of non-Error was thrown. Tauri commands reject with plain values:
 * `{ code, message }` or `{ Variant: details }`. Text itself is never kept. */
function rejectionKind(value: unknown): string {
  if (typeof value !== "object" || value === null) return typeof value;
  if ("code" in value && typeof value.code === "string") return value.code;
  return Object.keys(value)[0] ?? "object";
}

/** Error type and `bundle.js:line:column` frames. The message is left out on
 * purpose: it can quote what the user typed. */
export function describeError(error: unknown): { name: string; frames: string[] } {
  if (!(error instanceof Error)) return { name: `NonError.${rejectionKind(error)}`, frames: [] };
  const frames = [
    ...(error.stack ?? "").matchAll(/([\w.-]+\.(?:js|tsx?))(?:\?[^\s:)]*)?:(\d+):(\d+)/g),
  ]
    .slice(0, MAX_FRAMES)
    .map(([, file, line, column]) => `${file}:${line}:${column}`);
  return { name: error.name, frames };
}

/** Reports errors nothing caught, including React render errors. */
export function reportUncaughtErrors(): void {
  const report = (error: unknown): void => {
    void invoke("telemetry_ui_error", describeError(error)).catch(() => undefined);
  };
  window.addEventListener("error", (event) => {
    // Benign and frequent; carries no error object.
    if (event.message.startsWith("ResizeObserver loop")) return;
    report(event.error);
  });
  window.addEventListener("unhandledrejection", (event) => report(event.reason));
}
