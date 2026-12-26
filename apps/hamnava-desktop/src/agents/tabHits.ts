import type { WorkerId } from "../types/core";

/** One worker tab's rectangle in window-relative CSS pixels. */
export type TabRect = { id: WorkerId; x: number; y: number; width: number; height: number };

/**
 * One rectangle per element under `root` carrying `data-worker-id`, in DOM
 * order. With `clip` (the scrolling strip), each is cut to the part that is
 * visible, and tabs scrolled fully out of view are left out.
 */
export const collectTabRects = (root: HTMLElement, clip?: HTMLElement): TabRect[] => {
  const bounds = clip?.getBoundingClientRect();
  return Array.from(root.querySelectorAll<HTMLElement>("[data-worker-id]")).flatMap((el) => {
    const id = el.dataset.workerId;
    if (id === undefined) return [];
    const box = el.getBoundingClientRect();
    if (bounds === undefined) return [{ id, x: box.left, y: box.top, width: box.width, height: box.height }];
    const left = Math.max(box.left, bounds.left);
    const top = Math.max(box.top, bounds.top);
    const right = Math.min(box.right, bounds.right);
    const bottom = Math.min(box.bottom, bounds.bottom);
    if (right <= left || bottom <= top) return [];
    return [{ id, x: left, y: top, width: right - left, height: bottom - top }];
  });
};
