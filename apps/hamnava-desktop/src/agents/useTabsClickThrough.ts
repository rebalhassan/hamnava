import { useEffect, type RefObject } from "react";
import { cursorPosition, getCurrentWindow } from "@tauri-apps/api/window";
import { agentsSetInteractive } from "../bridge/coreCommands";

/** What takes the pointer in the tabs window: the tabs, the open card, Stop all. */
export const TAB_TARGETS = "[data-worker-id], .agents-card, .agents-stop-all";

/** How often the cursor is checked. */
const POLL_MS = 50;

type Box = { left: number; top: number; right: number; bottom: number; width: number; height: number };

/** Whether CSS point (x, y) lies in any box wider and taller than 1px. */
export function hitsAny(x: number, y: number, rects: Box[]): boolean {
  return rects.some(
    (rect) =>
      rect.width > 1 && rect.height > 1 && x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom,
  );
}

/**
 * Makes the tabs window take the pointer only over a tab, the card or Stop
 * all. A click-through window gets no pointer events at all, so the cursor
 * is polled in global coordinates, as the pet does. Errors keep the window
 * click-through: a third of the screen must never swallow clicks.
 */
export function useTabsClickThrough(root: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    // Linux uses the native input-region path; no polling there.
    if (!/Windows|Macintosh|Mac OS X/i.test(navigator.userAgent)) return undefined;
    const native = getCurrentWindow();
    let disposed = false;
    let pressed = false;
    let interactive: boolean | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const down = (): void => {
      pressed = true;
    };
    const up = (): void => {
      pressed = false;
    };
    const move = (event: PointerEvent): void => {
      if (event.buttons === 0) pressed = false;
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("pointerup", up, true);
    window.addEventListener("pointercancel", up, true);
    window.addEventListener("pointermove", move, true);
    window.addEventListener("blur", up);

    const set = async (value: boolean): Promise<void> => {
      if (interactive === value) return;
      interactive = value;
      await agentsSetInteractive(value);
    };
    const poll = async (): Promise<void> => {
      try {
        const [cursor, origin, scale] = await Promise.all([
          cursorPosition(),
          native.outerPosition(),
          native.scaleFactor(),
        ]);
        if (disposed) return;
        const x = (cursor.x - origin.x) / scale;
        const y = (cursor.y - origin.y) / scale;
        const targets = Array.from(root.current?.querySelectorAll(TAB_TARGETS) ?? []);
        const hit = hitsAny(
          x,
          y,
          targets.map((el) => el.getBoundingClientRect()),
        );
        await set(pressed ? interactive === true || hit : hit);
      } catch {
        await set(false).catch(() => undefined);
      } finally {
        if (!disposed) timer = setTimeout(() => void poll(), POLL_MS);
      }
    };
    void poll();
    return () => {
      disposed = true;
      clearTimeout(timer);
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("pointerup", up, true);
      window.removeEventListener("pointercancel", up, true);
      window.removeEventListener("pointermove", move, true);
      window.removeEventListener("blur", up);
      void agentsSetInteractive(false).catch(() => undefined);
    };
  }, [root]);
}
