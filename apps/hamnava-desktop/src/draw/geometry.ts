export type Px = { x: number; y: number };

const fmt = (n: number): string => String(Math.round(n * 10) / 10);
const pt = (p: Px): string => `${fmt(p.x)},${fmt(p.y)}`;

/** Fit native SVG glyph bounds on the monitor, shrinking only oversized labels. */
export function fitLabel(
  at: Px,
  box: { x: number; y: number; width: number; height: number },
  width: number,
  height: number,
  padding: number,
): Px & { scale: number } {
  const insetX = Math.min(padding, width / 2);
  const insetY = Math.min(padding, height / 2);
  const scale = Math.min(
    1,
    box.width > 0 ? (width - 2 * insetX) / box.width : 1,
    box.height > 0 ? (height - 2 * insetY) / box.height : 1,
  );
  const clamp = (n: number, min: number, max: number): number => Math.min(Math.max(n, min), max);
  return {
    x: clamp(at.x, insetX - box.x * scale, width - insetX - (box.x + box.width) * scale),
    y: clamp(at.y, insetY - box.y * scale, height - insetY - (box.y + box.height) * scale),
    scale,
  };
}

export function toPx([u, v]: [number, number], width: number, height: number): Px {
  return { x: (u / 10000) * width, y: (v / 10000) * height };
}

/** Catmull-Rom spline through every point, as cubic Béziers. */
export function smoothPath(points: Px[]): string {
  if (points.length === 0) return "";
  if (points.length < 3) return points.map((p, i) => `${i === 0 ? "M" : "L"}${pt(p)}`).join(" ");
  let d = `M${pt(points[0])}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const c1 = { x: p1.x + (p2.x - p0.x) / 6, y: p1.y + (p2.y - p0.y) / 6 };
    const c2 = { x: p2.x - (p3.x - p1.x) / 6, y: p2.y - (p3.y - p1.y) / 6 };
    d += ` C${pt(c1)} ${pt(c2)} ${pt(p2)}`;
  }
  return d;
}

/** Shaft plus a two-line head, drawn as one path so it animates in one stroke. */
export function arrowPath(from: Px, to: Px, head: number): string {
  const angle = Math.atan2(to.y - from.y, to.x - from.x) || 0;
  const wing = (offset: number): Px => ({
    x: to.x - head * Math.cos(angle + offset),
    y: to.y - head * Math.sin(angle + offset),
  });
  return `M${pt(from)} L${pt(to)} M${pt(wing(Math.PI / 6))} L${pt(to)} L${pt(wing(-Math.PI / 6))}`;
}

export function boxPath(a: Px, b: Px): string {
  const [x0, x1] = [Math.min(a.x, b.x), Math.max(a.x, b.x)];
  const [y0, y1] = [Math.min(a.y, b.y), Math.max(a.y, b.y)];
  return `M${fmt(x0)},${fmt(y0)} H${fmt(x1)} V${fmt(y1)} H${fmt(x0)} Z`;
}

/** Ellipse inside the box spanned by `a` and `b`, starting at its top so it draws clockwise. */
export function ellipsePath(a: Px, b: Px): string {
  const rx = Math.abs(b.x - a.x) / 2;
  const ry = Math.abs(b.y - a.y) / 2;
  const cx = Math.min(a.x, b.x) + rx;
  const top = Math.min(a.y, b.y);
  const bottom = top + 2 * ry;
  return `M${fmt(cx)},${fmt(top)} A${fmt(rx)},${fmt(ry)} 0 1 1 ${fmt(cx)},${fmt(bottom)} A${fmt(rx)},${fmt(ry)} 0 1 1 ${fmt(cx)},${fmt(top)}`;
}
