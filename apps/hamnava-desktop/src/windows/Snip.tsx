import { useEffect, useRef, useState, type JSX, type PointerEvent } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { snipCancel, snipCommit, type SnipRect } from "../bridge/coreCommands";
import { strokeToFractions, type Point } from "../snip/selection";

const WHOLE_SCREEN: SnipRect = { x: 0, y: 0, width: 1, height: 1 };
/** How long the laser's tail stays visible: short, like a real pointer's drift. */
const TAIL_MS = 220;
const NEON = "255, 45, 85";
const TAP_HINT = "Circle it · press Ask again to send · click for whole screen · Esc to cancel";
const HELD_HINT = "Circle it · let go of the Ask key to send · Esc to cancel";

interface TrailPoint extends Point {
  t: number;
}

/** Draws the fading tail: quadratic curves through midpoints, glow under a hot core. */
function drawTrail(ctx: CanvasRenderingContext2D, trail: TrailPoint[], now: number): void {
  ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height);
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  for (let i = 1; i < trail.length - 1; i++) {
    const [a, b, c] = [trail[i - 1], trail[i], trail[i + 1]];
    const life = Math.max(0, 1 - (now - b.t) / TAIL_MS);
    if (life === 0) continue;
    const start = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    const end = { x: (b.x + c.x) / 2, y: (b.y + c.y) / 2 };
    for (const [width, color, blur] of [
      [6 * life + 1.5, `rgba(${NEON}, ${0.3 * life})`, 10],
      [2 * life + 1, `rgba(255, 210, 220, ${0.75 * life})`, 0],
    ] as const) {
      ctx.beginPath();
      ctx.moveTo(start.x, start.y);
      ctx.quadraticCurveTo(b.x, b.y, end.x, end.y);
      ctx.lineWidth = width;
      ctx.strokeStyle = color;
      ctx.shadowColor = `rgb(${NEON})`;
      ctx.shadowBlur = blur;
      ctx.stroke();
    }
  }
}

/** Transparent overlay over the live screen: circle with a laser to snip,
 * click or Enter for the whole screen, Esc or right-click to cancel. */
export function Snip(): JSX.Element {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const stroke = useRef<Point[]>([]);
  const trail = useRef<TrailPoint[]>([]);
  const drawing = useRef(false);
  const frame = useRef<number | null>(null);
  const done = useRef(false);
  // A stroke can finish before Rust holds the frame; its commit waits for "snip-armed".
  const armed = useRef(false);
  const pending = useRef<(() => Promise<void>) | null>(null);
  // While the Ask hotkey is held, lifting the mouse keeps the circle; letting go of the key sends it.
  const held = useRef(false);
  const kept = useRef<Point[] | null>(null);
  const [hint, setHint] = useState<string | null>(TAP_HINT);

  const run = (action: () => Promise<void>): void => {
    // If Rust can't be reached the overlay must still go away: closing is
    // turned into hide + cancel on the Rust side.
    void action().catch(() => void getCurrentWindow().close());
  };
  const finish = (action: () => Promise<void>): void => {
    if (done.current) return;
    done.current = true;
    // The window is reused: a circle left on the canvas would flash at the next snip.
    kept.current = null;
    trail.current = [];
    const canvas = canvasRef.current;
    canvas?.getContext("2d")?.clearRect(0, 0, canvas.width, canvas.height);
    if (armed.current || action === snipCancel) run(action);
    else pending.current = action;
  };

  /** Commits the circled box, or the whole screen when nothing was circled. */
  const commitStroke = (): void => {
    drawing.current = false;
    const rect = strokeToFractions(stroke.current, {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    finish(() => snipCommit(rect ?? WHOLE_SCREEN));
  };

  const animate = (): void => {
    const ctx = canvasRef.current?.getContext("2d");
    const now = performance.now();
    if (kept.current) {
      // The finished circle stays on screen until the key is let go.
      if (ctx) drawTrail(ctx, kept.current.map((p) => ({ ...p, t: now })), now);
      frame.current = null;
      return;
    }
    trail.current = trail.current.filter((p) => now - p.t < TAIL_MS);
    if (ctx) drawTrail(ctx, trail.current, now);
    frame.current = trail.current.length > 0 || drawing.current ? requestAnimationFrame(animate) : null;
  };

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    const resize = (): void => {
      const canvas = canvasRef.current;
      if (!canvas) return;
      canvas.width = window.innerWidth * devicePixelRatio;
      canvas.height = window.innerHeight * devicePixelRatio;
      canvas.getContext("2d")?.setTransform(devicePixelRatio, 0, 0, devicePixelRatio, 0, 0);
    };
    resize();
    window.addEventListener("resize", resize);
    const onKeyDown = (evt: KeyboardEvent): void => {
      if (evt.key === "Escape") finish(snipCancel);
      else if (evt.key === "Enter") finish(() => snipCommit(WHOLE_SCREEN));
    };
    window.addEventListener("keydown", onKeyDown);
    const unlisteners: (() => void)[] = [];
    let disposed = false;
    const keep = (fn: () => void): void => (disposed ? fn() : void unlisteners.push(fn));
    // The window is reused: every new selection starts clean.
    void listen<{ selectionId: number; held: boolean }>("snip-begin", ({ payload }) => {
      held.current = payload.held;
      kept.current = null;
      done.current = false;
      armed.current = false;
      pending.current = null;
      drawing.current = false;
      stroke.current = [];
      trail.current = [];
      setHint(payload.held ? HELD_HINT : TAP_HINT);
      resize();
    })
      .then(keep)
      .catch(() => run(snipCancel));
    // The Ask hotkey pressed again: done, with the stroke so far or the whole screen.
    void listen("snip-finish", () => commitStroke())
      .then(keep)
      .catch(() => run(snipCancel));
    // The key was only tapped: the next press sends; a circle already drawn goes now.
    void listen("snip-tap", () => {
      held.current = false;
      setHint(TAP_HINT);
      if (kept.current) commitStroke();
    })
      .then(keep)
      .catch(() => run(snipCancel));
    void listen("snip-armed", () => {
      armed.current = true;
      const action = pending.current;
      pending.current = null;
      if (action) run(action);
    })
      .then(keep)
      .catch(() => run(snipCancel));
    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
      window.removeEventListener("resize", resize);
      window.removeEventListener("keydown", onKeyDown);
      if (frame.current !== null) cancelAnimationFrame(frame.current);
    };
  }, []);

  const add = (evt: PointerEvent<HTMLDivElement>): void => {
    const events = evt.nativeEvent.getCoalescedEvents?.() ?? [];
    for (const e of events.length > 0 ? events : [evt.nativeEvent]) {
      const point = { x: e.clientX, y: e.clientY };
      stroke.current.push(point);
      trail.current.push({ ...point, t: performance.now() });
    }
  };

  const onPointerDown = (evt: PointerEvent<HTMLDivElement>): void => {
    if (evt.button !== 0) {
      finish(snipCancel);
      return;
    }
    evt.currentTarget.setPointerCapture(evt.pointerId);
    drawing.current = true;
    stroke.current = [];
    kept.current = null;
    setHint(null);
    add(evt);
    if (frame.current === null) frame.current = requestAnimationFrame(animate);
  };

  const onPointerMove = (evt: PointerEvent<HTMLDivElement>): void => {
    if (drawing.current) add(evt);
  };

  const onPointerUp = (): void => {
    if (!drawing.current) return;
    const circled = strokeToFractions(stroke.current, { width: window.innerWidth, height: window.innerHeight });
    // A lifted finger never sends a circle (trackpads lift mid-gesture): the Ask key does.
    if (!circled && !held.current) {
      commitStroke();
      return;
    }
    drawing.current = false;
    if (circled) kept.current = stroke.current.slice();
    if (frame.current === null) frame.current = requestAnimationFrame(animate);
  };

  return (
    <div
      className="snip-root"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onContextMenu={(evt) => evt.preventDefault()}
    >
      <canvas ref={canvasRef} className="snip-canvas" />
      {hint && <p className="snip-hint">{hint}</p>}
    </div>
  );
}
