/** A rectangle in CSS pixels. */
export interface Area { x: number; y: number; width: number; height: number }
interface Size { width: number; height: number }

/** Where the pet sits on the stage, as CSS pixels; stage.css places it the same way. */
export const petArea = ({ width, height }: Size): Area => ({ x: width / 2 - 70, y: height * 0.36, width: 140, height: 140 });

/** The tune as one line across the screen, higher for higher notes, ending in a loop round `target`. */
export function tuneLine(notes: number[], target: Area, screen: Size): string {
  const { width, height } = screen;
  const low = Math.min(...notes);
  const range = Math.max(1, Math.max(...notes) - low);
  const points = notes.map((note, index) => ({
    x: width * (0.2 + (0.5 * index) / Math.max(1, notes.length - 1)),
    y: height * (0.28 - (0.17 * (note - low)) / range),
  }));
  let path = `M${width * 0.04} ${height * 0.34}`;
  let from = { x: width * 0.04, y: height * 0.34 };
  for (const point of points) {
    const middle = (from.x + point.x) / 2;
    path += ` C${middle} ${from.y} ${middle} ${point.y} ${point.x} ${point.y}`;
    from = point;
  }
  const centre = { x: target.x + target.width / 2, y: target.y + target.height / 2 };
  const [rx, ry] = [target.width / 2 - 2, target.height / 2 - 2];
  // The line arrives at the side of the target that faces the tune.
  const side = centre.y > from.y ? -1 : 1;
  const edge = centre.y + side * ry;
  const rightwards = centre.x >= from.x;
  const sweep = rightwards === (side === -1) ? 1 : 0;
  const bulge = width * 0.16;
  path += ` C${from.x + bulge} ${from.y} ${centre.x + (rightwards ? -bulge : bulge)} ${edge} ${centre.x} ${edge}`;
  const half = (y: number): string => ` A${rx} ${ry} 0 0 ${sweep} ${centre.x} ${y}`;
  return path + half(centre.y - side * ry) + half(edge);
}
