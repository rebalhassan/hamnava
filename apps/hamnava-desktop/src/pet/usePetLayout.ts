import { useEffect, useRef } from "react";
import { petInputRegion, petLayout } from "../bridge/coreCommands";

/** Content width while the chat bar is open (bubble and bar share it). */
export const OPEN_WIDTH_PX = 360;

/**
 * Reports the pet's layout to Rust whenever it changes. The bubble region
 * (`aboveRef`) and icon/bar region (`belowRef`) are always-mounted wrappers
 * whose heights are observed, so the window grows and shrinks with the
 * content; reports are coalesced to one per animation frame.
 */
export function usePetLayout(wide: boolean, typing: boolean, spriteSize: number) {
  const aboveRef = useRef<HTMLDivElement>(null);
  const belowRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let frame: number | null = null;
    let lastLayout = "";
    let lastRegion = "";
    const sync = (): void => {
      if (frame !== null) {
        return;
      }
      frame = requestAnimationFrame(() => {
        frame = null;
        const above = aboveRef.current?.offsetHeight ?? 0;
        const below = belowRef.current?.offsetHeight ?? 0;
        // Only talk to Rust when something changed: every reconfigure of
        // the window makes WebKitGTK repaint, which glitches on KDE.
        const width = wide ? Math.max(OPEN_WIDTH_PX, spriteSize) : spriteSize;
        const layoutKey = `${width}/${above}/${below}/${typing}`;
        if (layoutKey !== lastLayout) {
          lastLayout = layoutKey;
          void petLayout(width, above, below, typing);
        }
        // Linux's existing native input-region path. Windows/macOS use
        // cursor polling so gaps between the pieces also pass clicks through.
        const parts = [
          document.querySelector(".pet-sprite"),
          ...Array.from(aboveRef.current?.children ?? []),
          ...Array.from(belowRef.current?.children ?? []),
        ].filter((el): el is Element => el !== null);
        if (parts.length > 0) {
          const rects = parts.map((el) => el.getBoundingClientRect());
          const left = Math.min(...rects.map((r) => r.left));
          const top = Math.min(...rects.map((r) => r.top));
          const right = Math.max(...rects.map((r) => r.right));
          const bottom = Math.max(...rects.map((r) => r.bottom));
          const region = [
            Math.floor(left),
            Math.floor(top),
            Math.ceil(right - left),
            Math.ceil(bottom - top),
          ] as const;
          const regionKey = region.join("/");
          if (regionKey !== lastRegion) {
            lastRegion = regionKey;
            void petInputRegion(...region);
          }
        }
      });
    };
    sync();
    const observer = new ResizeObserver(sync);
    if (aboveRef.current) {
      observer.observe(aboveRef.current);
    }
    if (belowRef.current) {
      observer.observe(belowRef.current);
    }
    const mutations = new MutationObserver(sync);
    for (const el of [aboveRef.current, belowRef.current]) {
      if (el) {
        mutations.observe(el, { childList: true, subtree: true });
      }
    }
    return () => {
      observer.disconnect();
      mutations.disconnect();
      if (frame !== null) {
        cancelAnimationFrame(frame);
      }
    };
  }, [wide, typing, spriteSize]);

  return { aboveRef, belowRef };
}
