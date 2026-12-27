// What the measured values of the photos say: a star to follow, an empty piece of sky, and advice for the
// next night. No value here is a guess. What is not known is left out.
import type { Analysis } from "./session";

/** Places in the picture that the live view watches. Positions are parts of the width and the height. */
export type Guide = {
  star: [number, number];
  /** Where each photo sees the star, as a distance from its place in the first photo. Null: not in the stack. */
  path: ([number, number] | null)[];
  /** Width of this star in each photo in pixels. Null where it was not found. */
  widths: (number | null)[];
  /** Middle of the largest hole between the stars. */
  sky: [number, number] | null;
};

type Point = [number, number];
const far = (a: Point, b: Point) => Math.hypot(a[0] - b[0], a[1] - b[1]);

/** A bright star that stands alone and is not at the edge. The brightest ones are often burnt out, and
 *  then wider than the others. */
export function lonelyStar({ width, height, stars, fwhm }: Analysis): Point | undefined {
  const inside = ([x, y]: number[]) => x! > 0.12 * width && x! < 0.7 * width && y! > 0.14 * height && y! < 0.62 * height;
  const near = 0.035 * width, all = stars.slice(0, 250), typical = (s: number[]) => Math.abs(s[3]! / fwhm - 1) < 0.08;
  for (const room of [near, near / 3]) {
    const star = all.slice(3, 80).find((s) => inside(s) && typical(s) && all.every((o) => o === s || far([s[0], s[1]], [o[0], o[1]]) > room));
    if (star) return [star[0], star[1]];
  }
  return undefined;
}

/** The middle of the largest hole between the stars. It has many stars around it, so it is not the ground. */
export function emptySky({ width, height, stars }: Analysis, star: Point): Point | null {
  let best: Point | null = null, room = 0;
  for (let j = 0; j < 24; j++) {
    for (let i = 0; i < 36; i++) {
      const at: Point = [(0.12 + (0.76 * i) / 35) * width, (0.12 + (0.72 * j) / 23) * height];
      if (far(at, star) < 0.28 * width) continue;
      const sides = [0, 0, 0, 0];
      let near = Infinity;
      for (const [x, y] of stars) {
        const d = far(at, [x, y]);
        near = Math.min(near, d);
        if (d < 0.25 * width) sides[(x > at[0] ? 1 : 0) + (y > at[1] ? 2 : 0)]!++;
      }
      const around = sides.reduce((a, b) => a + b);
      if (near > room && around > 0.12 * stars.length && sides.every((n) => n > 0)) [best, room] = [at, near];
    }
  }
  return best;
}

/** Joins the measurements to one answer for the live view. `path` has two numbers for each photo. */
export function guide(all: (Analysis | null)[], reference: number, star: Point, path: Float64Array): Guide {
  const { width, height } = all[reference]!, widths: Guide["widths"] = [], way: Guide["path"] = [];
  all.forEach((a, i) => {
    const [dx, dy] = [path[2 * i]!, path[2 * i + 1]!];
    way.push(Number.isFinite(dx) ? [dx / width, dy / height] : null);
    const found = Number.isFinite(dx) && a?.stars.find((s) => far([s[0], s[1]], [star[0] + dx, star[1] + dy]) < 2.5);
    widths.push(found ? found[3] : null);
  });
  const sky = emptySky(all[reference]!, star);
  return { star: [star[0] / width, star[1] / height], path: way, widths, sky: sky && [sky[0] / width, sky[1] / height] };
}

const TIMES = [1, 2, 3, 4, 5, 6, 8, 10, 13, 15, 20, 25, 30, 45, 60, 90, 120, 180, 240, 300];
const time = (s: number) => (s < 120 ? `${s} seconds` : `${s / 60} minutes`);

/** Advice about the exposure time, or nothing when the photos are near the best time. The noise of the
 *  camera is small when the light of the sky brings 9.75 times its variance: it then adds 5 %. */
export function advice(all: (Analysis | null)[]): string | undefined {
  const found = all.flatMap((a) => {
    const { dark, gain } = a?.grain?.[1] ?? { dark: 0, gain: 0 }, { exposure_s: seconds, developed } = a?.source.meta ?? {};
    const light = gain * (a?.sky[1] ?? 0);
    return seconds && !developed && dark > 0 && light > 0 ? [{ seconds, ratio: dark / light }] : [];
  }).sort((a, b) => a.ratio - b.ratio);
  if (found.length < Math.max(3, all.length / 2)) return;
  const at = (q: number) => found[Math.floor(q * (found.length - 1))]!;
  const { seconds, ratio } = at(0.5);
  // Photos that disagree do not know the noise of the camera.
  if (at(0.75).ratio > 1.6 * at(0.25).ratio) return;
  const need = 9.75 * ratio, nearest = (s: number) => TIMES.reduce((a, b) => (Math.abs(Math.log(b / s)) < Math.abs(Math.log(a / s)) ? b : a));
  if (need > 2 && nearest(seconds * need) > seconds) {
    const why = ratio > 1 ? "Most of the noise in these photos comes from the camera." : `The camera makes each photo ${Math.round((Math.sqrt(1 + ratio) - 1) * 100)} % noisier than the sky does.`;
    return `${why} Next time, expose about ${time(nearest(seconds * need))}${seconds * need > 400 ? " or longer" : ""} if the stars stay round.`;
  }
  // 2.5 times the need: then the camera adds only 2 %.
  const enough = nearest(seconds * need * 2.5);
  if (seconds > 10 && enough < seconds / 2) return `Shorter photos are enough at this place: about ${time(enough)}. The stars stay rounder, and the result is as good with the same total time.`;
  return undefined;
}
