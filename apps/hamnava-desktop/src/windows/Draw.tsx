import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type JSX } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { arrowPath, boxPath, ellipsePath, fitLabel, smoothPath, toPx, type Px } from "../draw/geometry";
import { timeline, type TimedCue } from "../draw/timeline";
import type { DrawShape } from "../types/core";
import "../draw/draw.css";

interface Scene {
  generation: number;
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
  hold_ms: number;
  shapes: DrawShape[];
  /** Where the pointer emerges beside the pet, so they set off together. */
  pet?: Px | null;
}

const FADE_MS = 300;
// A plain triangle whose tip sits on the target point.
const CURSOR_PATH = "M0 0 L5 17 L17 5 Z";
const easing = "cubic-bezier(0.22, 1, 0.36, 1)";
const translate = (p: Px): string => `translate(${p.x}px, ${p.y}px)`;
const timing = (cue: TimedCue): CSSProperties => ({ animationDelay: `${cue.actionAtMs}ms`, animationDuration: `${cue.actionMs}ms` });
const sameMonitor = (a: Scene, b: Scene): boolean => a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height && a.scale === b.scale;

function pathFor(shape: DrawShape, scene: Scene): string {
  const px = shape.points.map((p) => toPx(p, scene.width, scene.height));
  const [a, b] = [px[0], px[px.length - 1]];
  switch (shape.kind) {
    case "arrow": return arrowPath(a, b, 18 * scene.scale);
    case "box": return boxPath(px[0], px[1]);
    case "circle": return ellipsePath(px[0], px[1]);
    case "path": return smoothPath(px);
    // Separate subpaths avoid connecting the end of one text line to the next.
    case "underline": return px.map((p, i) => `${i % 2 ? "L" : "M"}${p.x},${p.y}`).join(" ");
    default: return "";
  }
}

function DrawLabel({ shape, scene, style }: { shape: DrawShape; scene: Scene; style: CSSProperties }): JSX.Element {
  const ref = useRef<SVGTextElement>(null);
  useLayoutEffect(() => {
    const label = ref.current;
    if (!label) return;
    const fit = fitLabel(toPx(shape.points[0], scene.width, scene.height), label.getBBox(), scene.width, scene.height, 4 * scene.scale);
    label.setAttribute("transform", `translate(${fit.x} ${fit.y}) scale(${fit.scale})`);
  }, [scene, shape]);
  return (
    <text ref={ref} className="draw-label" x={0} y={0} style={{ ...style, fontSize: 18 * scene.scale, strokeWidth: 4 * scene.scale }}>
      {shape.text}
    </text>
  );
}

/** A red pill beside the pointer tip. It lives inside the pointer group, so it rides along with every glide. */
function PointerPill({ text, scene, stop, style }: { text: string; scene: Scene; stop: Px; style: CSSProperties }): JSX.Element {
  const ref = useRef<SVGTextElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  useLayoutEffect(() => {
    const box = ref.current?.getBBox?.();
    if (box) setSize({ width: box.width, height: box.height });
  }, [text, scene.scale]);
  const s = scene.scale;
  const width = size.width + 20 * s;
  const height = Math.max(size.height, 13 * s) + 10 * s;
  // Near the right or bottom edge the pill sits on the other side of the tip, so it stays on screen.
  const x = stop.x > scene.width * 0.75 ? -width - 6 * s : 16 * s;
  const y = stop.y > scene.height * 0.9 ? -height - 6 * s : 18 * s;
  return (
    <g className="draw-pill" transform={`translate(${x} ${y})`} style={style}>
      <rect width={width} height={height} rx={height / 2} />
      <text ref={ref} x={10 * s} y={height / 2} dominantBaseline="central" style={{ fontSize: 13 * s }}>{text}</text>
    </g>
  );
}

interface Spot { key: number; cue: TimedCue; x: number; y: number; width: number; height: number; radius: number }

/** The lit area of a spotlight: its two corners, with a little breathing room. */
function spotFor(shape: DrawShape, cue: TimedCue, key: number, scene: Scene): Spot {
  const px = shape.points.map((p) => toPx(p, scene.width, scene.height));
  const pad = 8 * scene.scale;
  const x = Math.min(...px.map(p => p.x)) - pad;
  const y = Math.min(...px.map(p => p.y)) - pad;
  const width = Math.max(...px.map(p => p.x)) + pad - x;
  const height = Math.max(...px.map(p => p.y)) + pad - y;
  return { key, cue, x, y, width, height, radius: Math.min(12 * scene.scale, width / 2, height / 2) };
}

/** Dims the screen except the lit areas. Each hole irises in onto its target as the pointer arrives. */
function Spotlight({ spots, scene }: { spots: Spot[]; scene: Scene }): JSX.Element {
  const maskId = `draw-spot-${scene.generation}`;
  const shape = (spot: Spot) => ({ x: spot.x, y: spot.y, width: spot.width, height: spot.height, rx: spot.radius });
  const origin = (spot: Spot) => `${spot.x + spot.width / 2}px ${spot.y + spot.height / 2}px`;
  return (
    <g className="draw-spotlight" style={{ animationDelay: `${spots[0].cue.actionAtMs}ms` }}>
      <mask id={maskId}>
        <rect width={scene.width} height={scene.height} fill="white" />
        {spots.map(spot => (
          <rect key={spot.key} className="draw-spot-hole" {...shape(spot)} fill="black" style={{
            animationDelay: `${spot.cue.actionAtMs}ms`, animationDuration: `${Math.max(1, spot.cue.actionMs)}ms`, transformOrigin: origin(spot),
          }} />
        ))}
      </mask>
      <rect className="draw-spot-dim" width={scene.width} height={scene.height} mask={`url(#${maskId})`} />
      {spots.map(spot => (
        <rect key={spot.key} className="draw-spot-ring" {...shape(spot)} style={{
          animationDelay: `${spot.cue.actionAtMs + spot.cue.actionMs * 0.6}ms`, strokeWidth: 2 * scene.scale,
        }} />
      ))}
    </g>
  );
}

function hide(generation: number): void {
  void invoke("draw_hide", { generation }).catch(() => console.warn("Could not hide the drawing overlay."));
}

/** Installs one scene's keyframes. An inline <style> would do in development, but
 * the release CSP blocks those, and the pointer would jump instead of gliding. */
function useKeyframes(css: string): void {
  useLayoutEffect(() => {
    if (!css || !("adoptedStyleSheets" in document)) return;
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    return () => {
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((each) => each !== sheet);
    };
  }, [css]);
}

/** The pointer's route and click presses, as keyframes named after the scene. */
function keyframesFor(scene: Scene, plan: ReturnType<typeof timeline>): string {
  const percent = (time: number): string => `${100 * time / Math.max(1, plan.duration)}%`;
  const route = plan.frames.map(frame => `${percent(frame.time)} { transform: ${translate(frame.point)}; }`).join("\n");
  const presses = plan.cues.flatMap((cue, i) => scene.shapes[i].kind === "click" ? [
    `${percent(cue.actionAtMs)} { transform: scale(1); }`,
    `${percent(cue.actionAtMs + cue.actionMs * 80 / 460)} { transform: scale(0.82); }`,
    `${percent(cue.actionAtMs + cue.actionMs * 160 / 460)} { transform: scale(1); }`,
  ] : []).join("\n");
  return `@keyframes draw-route-${scene.generation} { ${route} }
@keyframes draw-press-${scene.generation} { 0% { transform: scale(1); } ${presses} 100% { transform: scale(1); } }`;
}

/** Shared, display-only SVG overlay. Animation runs in the webview, not native IPC. */
export function Draw(): JSX.Element | null {
  const [scene, setScene] = useState<Scene | null>(null);
  const [leaving, setLeaving] = useState(false);
  const cursor = useRef<SVGGElement>(null);
  const lastPointer = useRef<{ scene: Scene; at: Px } | null>(null);

  useEffect(() => {
    document.documentElement.classList.add("draw-window");
    let timers: number[] = [];
    let disposed = false;
    let stopListening: (() => void) | undefined;
    void listen<Scene>("draw", ({ payload }) => {
      if (disposed) return;
      // Sample once on replacement, so an interrupted glide continues from its
      // visible position, not its old destination. No per-frame JS is needed.
      const node = cursor.current;
      const matrix = node?.getCTM?.();
      const viewport = node?.ownerSVGElement?.getCTM?.();
      if (lastPointer.current && matrix && viewport) {
        const local = viewport.inverse().multiply(matrix);
        lastPointer.current.at = { x: local.e, y: local.f };
      }
      timers.forEach(clearTimeout);
      timers = [];
      setLeaving(false);
      if (payload.shapes.length === 0) {
        lastPointer.current = null;
        setScene(null);
        hide(payload.generation);
        return;
      }
      setScene(payload);
      timers = [
        window.setTimeout(() => setLeaving(true), payload.hold_ms),
        window.setTimeout(() => {
          lastPointer.current = null;
          setScene(null);
          hide(payload.generation);
        }, payload.hold_ms + FADE_MS),
      ];
    }).then((stop) => {
      if (disposed) { stop(); return; }
      stopListening = stop;
      return invoke<void>("draw_ready");
    }).catch(() => console.warn("Could not connect the drawing overlay."));
    return () => {
      disposed = true;
      timers.forEach(clearTimeout);
      stopListening?.();
      document.documentElement.classList.remove("draw-window");
    };
  }, []);

  const glideFrom = useMemo(() => {
    const last = lastPointer.current;
    if (last && scene && sameMonitor(last.scene, scene)) return last.at;
    return scene?.pet ?? null;
  }, [scene]);
  const plan = useMemo(() => scene ? timeline(scene.shapes, scene.width, scene.height, scene.hold_ms, glideFrom) : null, [scene, glideFrom]);
  useEffect(() => {
    lastPointer.current = scene && plan?.finalPointer ? { scene, at: plan.finalPointer } : null;
    if (!scene || !plan?.finalPointer) return;
    // The pet rides this same route natively, so it never needs per-frame IPC.
    const frames = plan.frames.map(({ time, point }) => ({ time, x: scene.x + point.x, y: scene.y + point.y }));
    void invoke("draw_route", { generation: scene.generation, scale: scene.scale, holdMs: scene.hold_ms, frames })
      .catch(() => console.warn("Could not send the pointer route to the pet."));
  }, [scene, plan]);
  useKeyframes(useMemo(() => scene && plan ? keyframesFor(scene, plan) : "", [scene, plan]));
  if (!scene || !plan) return null;

  const routeName = `draw-route-${scene.generation}`;
  const pressName = `draw-press-${scene.generation}`;
  const spots = plan.cues.flatMap((cue, i) => scene.shapes[i].kind === "spotlight" && scene.shapes[i].points.length > 0
    ? [spotFor(scene.shapes[i], cue, i, scene)] : []);
  const final = plan.finalPointer;
  const first = plan.frames[0]?.point;
  const cursorStyle = final ? {
    transform: translate(final),
    animation: `${routeName} ${plan.duration}ms ${easing} both`,
    "--from-x": `${(glideFrom?.x ?? first?.x ?? final.x) - final.x}px`,
    "--from-y": `${(glideFrom?.y ?? first?.y ?? final.y) - final.y}px`,
  } as CSSProperties : {};

  return (
    <svg key={scene.generation} className="draw-layer" data-leaving={leaving} viewBox={`0 0 ${scene.width} ${scene.height}`} preserveAspectRatio="none" aria-hidden="true">
      {spots.length > 0 && <Spotlight spots={spots} scene={scene} />}
      {scene.shapes.map((shape, i) => {
        const cue = plan.cues[i];
        const style = timing(cue);
        if (shape.kind === "label") return <DrawLabel key={i} shape={shape} scene={scene} style={style} />;
        if (shape.kind === "point" || shape.kind === "click" || shape.kind === "spotlight") return null;
        const strokeStyle = shape.kind === "box" ? { ...style, animationName: "none", strokeDashoffset: 0 } : style;
        return (
          <g key={i} className={shape.kind === "box" ? "draw-box-grow" : undefined}
            style={shape.kind === "box" ? { ...style, transformOrigin: `${cue.at!.x}px ${cue.at!.y}px` } : undefined}>
            <path className="draw-halo" d={pathFor(shape, scene)} pathLength={1} style={{ ...strokeStyle, strokeWidth: 6 * scene.scale }} />
            <path className="draw-stroke" d={pathFor(shape, scene)} pathLength={1} style={{ ...strokeStyle, strokeWidth: 3 * scene.scale }} />
          </g>
        );
      })}
      {plan.cues.map((cue, i) => scene.shapes[i].kind === "click" && cue.at && (
        <g key={`click-${i}`} transform={`translate(${cue.at.x} ${cue.at.y})`}>
          <circle className="draw-click-ring" r={10 * scene.scale}
            style={{ animationDelay: `${cue.actionAtMs + cue.actionMs * 160 / 460}ms`, animationDuration: `${cue.actionMs * 300 / 460}ms`, strokeWidth: 2 * scene.scale }} />
        </g>
      ))}
      {final && (
        <g ref={cursor} className={glideFrom ? "draw-pointer draw-pointer-glide" : "draw-pointer"} style={cursorStyle}>
          <g className="draw-press" style={{ animation: `${pressName} ${plan.duration}ms ${easing} both` }}>
            <path className="draw-cursor" d={CURSOR_PATH} transform={`scale(${scene.scale * 20 / 24})`} />
          </g>
          {plan.cues.map((cue, i) => {
            const text = scene.shapes[i].text.trim();
            if (!cue.to || !text) return null;
            // Shown from arrival until the pointer sets off for the next stop.
            const next = plan.cues.slice(i + 1).find(c => c.at);
            return <PointerPill key={`pill-${i}`} text={text} scene={scene} stop={cue.to} style={{
              animationDelay: `${cue.endMs}ms`,
              animationDuration: next ? `${Math.max(1, next.actionAtMs - cue.endMs)}ms` : "160ms",
              animationName: next ? "caption-hold" : "label-in",
            }} />;
          })}
        </g>
      )}
    </svg>
  );
}
