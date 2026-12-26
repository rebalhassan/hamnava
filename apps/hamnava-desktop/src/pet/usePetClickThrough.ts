import { useEffect, type RefObject } from "react";
import { cursorPosition, getCurrentWindow } from "@tauri-apps/api/window";

/** Restore hit testing over visible UI even while the OS is ignoring mouse events. */
export function usePetClickThrough(root: RefObject<HTMLDivElement | null>): void {
  useEffect(() => {
    // Linux keeps its existing native input-region path. No cursor polling there.
    if (!/Windows|Macintosh|Mac OS X/i.test(navigator.userAgent)) return;
    const native = getCurrentWindow();
    let disposed = false;
    let pressed = false;
    let ignored: boolean | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const down = (): void => { pressed = true; };
    const up = (): void => { pressed = false; };
    const move = (event: PointerEvent): void => {
      // Native dragging can consume pointerup; the next move releases the lock.
      if (event.buttons === 0) pressed = false;
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("pointerup", up, true);
    window.addEventListener("pointercancel", up, true);
    window.addEventListener("pointermove", move, true);
    window.addEventListener("blur", up);

    const setIgnored = async (value: boolean): Promise<void> => {
      if (ignored === value) return;
      await native.setIgnoreCursorEvents(value);
      ignored = value;
    };
    const poll = async (): Promise<void> => {
      try {
        // Global coordinates are necessary: ignored windows get no pointerenter.
        const [cursor, origin, scale] = await Promise.all([
          cursorPosition(), native.outerPosition(), native.scaleFactor(),
        ]);
        if (disposed) return;
        const x = (cursor.x - origin.x) / scale;
        const y = (cursor.y - origin.y) / scale;
        const pieces = root.current?.querySelectorAll(
          ":scope > .pet-sprite, .pet-above > *, .pet-below > *",
        );
        const hit = Array.from(pieces ?? []).some((piece) => {
          const rect = piece.getBoundingClientRect();
          // Exclude screen-reader-only hints and empty wrappers.
          return rect.width > 1 && rect.height > 1 &&
            x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom;
        });
        await setIgnored(!pressed && !hit);
      } catch {
        // Fail open: an IPC error must never leave the pet permanently unclickable.
        await setIgnored(false).catch(() => undefined);
      } finally {
        if (disposed) {
          await native.setIgnoreCursorEvents(false).catch(() => undefined);
        } else {
          // Schedule only after completion; slow IPC cannot stack up stale writes.
          timer = setTimeout(() => void poll(), 50);
        }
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
      void native.setIgnoreCursorEvents(false).catch(() => undefined);
    };
  }, [root]);
}
