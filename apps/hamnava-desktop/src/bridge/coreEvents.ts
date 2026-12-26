import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CoreEvent } from "../types/core";

/** Subscribes to core events for this window. Returns the unlisten
 * function; callers must invoke it on unmount to avoid leaking the
 * listener across re-renders. */
export const onCoreEvent = (handler: (event: CoreEvent) => void): Promise<UnlistenFn> =>
  listen<CoreEvent>("core-event", (event) => handler(event.payload));
