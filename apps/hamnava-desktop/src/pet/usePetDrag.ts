import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  petDragDelta,
  petDragStart,
  petUsesLayerShell,
  savePetPosition,
} from "../bridge/coreCommands";

/** Pointer travel (CSS px) before a press becomes a drag instead of a click. */
const DRAG_THRESHOLD_PX = 4;

interface Press {
  startX: number;
  startY: number;
  dragging: boolean;
}

export interface DragHandlers {
  onPointerDown: (evt: ReactPointerEvent<HTMLElement>) => void;
  onPointerMove: (evt: ReactPointerEvent<HTMLElement>) => void;
  onPointerUp: (evt: ReactPointerEvent<HTMLElement>) => void;
  onPointerCancel: (evt: ReactPointerEvent<HTMLElement>) => void;
  onLostPointerCapture: (evt: ReactPointerEvent<HTMLElement>) => void;
}

/**
 * Click-or-drag handling for the sprite. A press that moves less than
 * DRAG_THRESHOLD_PX is a click (`onClick`); more is a drag. On
 * gtk-layer-shell the drag is driven from here (offsets from the grab
 * point, applied by Rust); everywhere else the OS drags the window and
 * the position is persisted shortly after it stops moving.
 */
export function usePetDrag(onClick: () => void): DragHandlers {
  const [usesLayerShell, setUsesLayerShell] = useState(false);
  const pressRef = useRef<Press | null>(null);
  const pendingOffsetRef = useRef<{ x: number; y: number } | null>(null);
  const rafRef = useRef<number | null>(null);
  const saveDebounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    petUsesLayerShell()
      .then(setUsesLayerShell)
      .catch(() => setUsesLayerShell(false));
  }, []);

  useEffect(() => {
    if (usesLayerShell) {
      return;
    }
    let unlisten: (() => void) | undefined;
    void getCurrentWindow()
      .onMoved(() => {
        if (saveDebounceRef.current !== null) {
          clearTimeout(saveDebounceRef.current);
        }
        saveDebounceRef.current = setTimeout(() => {
          void savePetPosition();
        }, 300);
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      unlisten?.();
      if (saveDebounceRef.current !== null) {
        clearTimeout(saveDebounceRef.current);
      }
    };
  }, [usesLayerShell]);

  const flushOffset = (): void => {
    rafRef.current = null;
    const offset = pendingOffsetRef.current;
    if (offset !== null) {
      void petDragDelta(offset.x, offset.y);
    }
  };

  const finish = (evt: ReactPointerEvent<HTMLElement>, released: boolean): void => {
    const press = pressRef.current;
    pressRef.current = null;
    if (evt.currentTarget.hasPointerCapture(evt.pointerId)) {
      evt.currentTarget.releasePointerCapture(evt.pointerId);
    }
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    const offset = pendingOffsetRef.current;
    pendingOffsetRef.current = null;
    if (press === null) {
      return;
    }
    if (!press.dragging) {
      if (released) {
        onClick();
      }
      return;
    }
    if (usesLayerShell) {
      const settle = offset === null ? Promise.resolve() : petDragDelta(offset.x, offset.y);
      void settle.then(() => savePetPosition());
    }
  };

  const onPointerDown = (evt: ReactPointerEvent<HTMLElement>): void => {
    if (evt.button !== 0) {
      return;
    }
    pressRef.current = { startX: evt.clientX, startY: evt.clientY, dragging: false };
    if (usesLayerShell) {
      evt.currentTarget.setPointerCapture(evt.pointerId);
    }
  };

  const onPointerMove = (evt: ReactPointerEvent<HTMLElement>): void => {
    const press = pressRef.current;
    if (press === null) {
      return;
    }
    if ((evt.buttons & 1) === 0) {
      finish(evt, false);
      return;
    }
    const dx = evt.clientX - press.startX;
    const dy = evt.clientY - press.startY;
    if (!press.dragging) {
      if (Math.hypot(dx, dy) < DRAG_THRESHOLD_PX) {
        return;
      }
      press.dragging = true;
      if (!usesLayerShell) {
        pressRef.current = null;
        void getCurrentWindow().startDragging();
        return;
      }
      void petDragStart();
    }
    pendingOffsetRef.current = { x: dx, y: dy };
    if (rafRef.current === null) {
      rafRef.current = requestAnimationFrame(flushOffset);
    }
  };

  return {
    onPointerDown,
    onPointerMove,
    onPointerUp: (evt) => finish(evt, true),
    onPointerCancel: (evt) => finish(evt, false),
    onLostPointerCapture: (evt) => finish(evt, false),
  };
}
