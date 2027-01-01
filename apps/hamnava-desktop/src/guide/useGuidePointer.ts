import { useEffect, useState } from "react";
import { guideClear, guidePoint } from "../bridge/stageCommands";

/** Lets the page settle after a change or a scroll before measuring. */
const SETTLE_MS = 220;

const find = (name: string): HTMLElement | null => document.querySelector(`[data-guide="${name}"]`);

// One at a time: a clear that overtook the next box would erase it.
let queue: Promise<unknown> = Promise.resolve();
const send = (work: () => Promise<void>): void => {
  queue = queue.then(work).catch(() => undefined);
};

/** Has the pet point at the first of `targets` on the page, by `data-guide` name.
 *
 * Every target gets a box of its own, drawn from scratch. It goes away as soon as
 * the user does anything, and comes back when they return to the window.
 * Returns the name of the target that was found. */
export function useGuidePointer(targets: readonly string[]): string | null {
  const [found, setFound] = useState<string | null>(null);
  const names = targets.join(" ");

  useEffect(() => {
    const wanted = names.split(" ").filter(Boolean);
    const look = (): void => setFound(wanted.find((name) => find(name)) ?? null);
    look();
    const observer = new MutationObserver(look);
    observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ["data-guide"] });
    return () => observer.disconnect();
  }, [names]);

  useEffect(() => {
    if (!found) return;
    let timer: number | undefined;
    let shown = false;
    const clear = (): void => {
      clearTimeout(timer);
      if (shown) send(guideClear);
      shown = false;
    };
    const point = (): void => {
      clear();
      find(found)?.scrollIntoView?.({ block: "nearest" });
      timer = window.setTimeout(() => {
        const element = find(found);
        if (!element) return;
        const { x, y, width, height } = element.getBoundingClientRect();
        shown = true;
        send(() => guidePoint({ x, y, width, height, click: element.dataset.guideClick !== "false" }));
      }, SETTLE_MS);
    };
    if (document.hasFocus()) point();
    window.addEventListener("focus", point);
    const ends = ["blur", "pointerdown", "keydown", "wheel", "resize"] as const;
    ends.forEach((name) => window.addEventListener(name, clear, { passive: true }));
    return () => {
      window.removeEventListener("focus", point);
      ends.forEach((name) => window.removeEventListener(name, clear));
      clear();
    };
  }, [found]);

  return found;
}
