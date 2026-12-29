// The crop frame on a picture that is turned by a small angle. All positions are shares of the picture after
// its quarter turns, from 0 to 1.
import { clamp } from "./dom";
import type { Look } from "./tools";

export type Crop = Look["crop"];
/** Width and height of the picture after its quarter turns. */
export type Size = readonly [number, number];
type Point = [number, number];

export const WHOLE: Crop = [0, 0, 1, 1];
/** Shortest side of a crop. */
export const LEAST = 0.1;

/** Turns a position around the centre of the picture. Positive degrees go to the right. */
export function spin([x, y]: Point, degrees: number, [w, h]: Size): Point {
  const a = (degrees * Math.PI) / 180, [sin, cos] = [Math.sin(a), Math.cos(a)], [dx, dy] = [(x - 0.5) * w, (y - 0.5) * h];
  return [0.5 + (cos * dx - sin * dy) / w, 0.5 + (sin * dx + cos * dy) / h];
}

/** Says if the picture fills the frame, so that it has no black corner. */
export function fits([l, t, r, b]: Crop, tilt: number, size: Size): boolean {
  const inside = (v: number) => v > -1e-4 && v < 1 + 1e-4;
  return [l, t, r, b].every(inside) && (tilt === 0 || ([[l, t], [r, t], [l, b], [r, b]] as Point[]).every((p) => spin(p, -tilt, size).every(inside)));
}

/** The largest frame with the same centre and shape that the picture fills. */
function shrink(c: Crop, tilt: number, size: Size): Crop {
  const [x, y] = [(c[0] + c[2]) / 2, (c[1] + c[3]) / 2], [w, h] = [(c[2] - c[0]) / 2, (c[3] - c[1]) / 2];
  const at = (k: number): Crop => [x - w * k, y - h * k, x + w * k, y + h * k];
  if (fits(c, tilt, size)) return c;
  let [low, high] = [0, 1];
  for (let i = 0; i < 24; i++) {
    const k = (low + high) / 2;
    if (fits(at(k), tilt, size)) low = k;
    else high = k;
  }
  return at(low).map((v) => clamp(v)) as Crop;
}

/** The frame for another angle. It turns around its own centre, so the same thing stays in the middle.
 *  `ratio` is the width of the frame divided by its height, both in shares. */
export function refit(from: { crop: Crop; tilt: number }, tilt: number, ratio: number | undefined, size: Size): Crop {
  const [l, t, r, b] = from.crop;
  let [w, h] = [r - l, b - t];
  if (ratio) [w, h] = [Math.min(w, h * ratio), Math.min(h, w / ratio)];
  const [x, y] = spin([(l + r) / 2, (t + b) / 2], tilt - from.tilt, size);
  return shrink([x - w / 2, y - h / 2, x + w / 2, y + h / 2], tilt, size);
}

/** The same frame after a quarter turn of the picture to the right. */
export const quarter = ([l, t, r, b]: Crop): Crop => [1 - b, l, 1 - t, r];
