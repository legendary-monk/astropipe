// Draws the scales of the photos: one mark for each photo, from the first to the last one.
import { surface } from "./charts";

/** Colours of the marks. The same values are in style.css. */
export const INK = { lit: "#f4f4f4", off: "#6a6a6a", dim: "#a6a6a6", line: "#3c3c3c", flag: "#f2a446" };

/** Middle of mark `i` of `n` over the width `w`. */
export const place = (i: number, n: number, w: number) => ((i + 0.5) * w) / Math.max(1, n);
/** The mark at a position from 0 to 1. */
export const markAt = (share: number, n: number) => Math.min(n - 1, Math.max(0, Math.floor(share * n)));

/** The range of most values. One bad photo must not flatten the others, so it can lie outside. */
export function range(values: number[], floor = 0.06): [number, number] {
  const v = values.filter(Number.isFinite).sort((a, b) => a - b);
  if (!v.length) return [0, 1];
  const q = (p: number) => v[Math.min(v.length - 1, Math.round(p * (v.length - 1)))]!;
  const [low, mid, high] = [q(0.03), q(0.5), q(0.97)];
  // Small differences stay small on the scale.
  const half = Math.max(high - mid, mid - low, Math.abs(mid) * floor, 1e-9) * 1.3;
  return [mid - half, mid + half];
}

export type Mark = { value: number; tone: keyof typeof INK };

/** Marks on a common scale, with a line for a limit and one through a chosen mark. */
export function lane(canvas: HTMLCanvasElement, marks: Mark[], [low, high]: [number, number], { limit, at = -1 }: { limit?: number; at?: number } = {}) {
  const s = surface(canvas);
  if (!s) return;
  const { c, w, h } = s, wide = Math.min(6, Math.max(1.5, (w / Math.max(1, marks.length)) * 0.45)), tall = 5;
  const y = (v: number) => tall / 2 + (1 - Math.min(1, Math.max(0, (v - low) / (high - low)))) * (h - tall);
  if (limit !== undefined) {
    c.fillStyle = INK.flag;
    c.fillRect(0, Math.round(y(limit)) - 0.5, w, 1);
  }
  if (at >= 0) {
    c.fillStyle = INK.off;
    c.fillRect(Math.round(place(at, marks.length, w)) - 0.5, 0, 1, h);
  }
  marks.forEach(({ value, tone }, i) => {
    if (!Number.isFinite(value)) return;
    c.fillStyle = INK[tone];
    c.fillRect(place(i, marks.length, w) - wide / 2, y(value) - tall / 2, wide, tall);
  });
}

/** The scale itself: a line for each photo, a longer one for every tenth. */
export function ticks(canvas: HTMLCanvasElement, tones: (keyof typeof INK)[]) {
  const s = surface(canvas);
  if (!s) return;
  const { c, w, h } = s, n = tones.length;
  tones.forEach((tone, i) => {
    const long = n < 25 ? i % 5 === 0 : i % 10 === 0;
    c.fillStyle = INK[tone];
    c.fillRect(Math.round(place(i, n, w)) - 0.5, 0, n > w / 3 ? 1 : 1.5, long ? h : h * 0.6);
  });
}

/** Short capture time. */
export const clock = (time: string | undefined, seconds = false) => time?.match(/(\d\d:\d\d:\d\d)[.\d]*Z?$/)?.[1]!.slice(0, seconds ? 8 : 5) ?? "";
