// A drawn sky for the first visit. It shows what stacking does: more photos, less noise.
import { clamp } from "./dom";

const [W, H] = [720, 480];

/** Repeatable values from 0 to 1. */
function chance(seed: number) {
  let s = seed;
  return () => (s = (s * 16807) % 2147483647) / 2147483647;
}

/** Light of the sky: a band of the Milky Way with dark clouds, two nebulae and stars. */
function sky(): Float32Array {
  const next = chance(11), light = new Float32Array(W * H * 3);
  const waves = Array.from({ length: 22 }, (_, i) => {
    const size = 0.006 * 1.19 ** i, turn = next() * 6.28;
    return { x: Math.cos(turn) * size, y: Math.sin(turn) * size, at: next() * 6.28, high: 1 / 1.19 ** i };
  });
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const cloud = waves.reduce((s, w) => s + w.high * Math.sin(w.x * x + w.y * y + w.at + 0.9 * Math.sin(w.y * 1.7 * x - w.x * 1.7 * y)), 0) / 2.6;
      const across = (y - H * 0.95 + x * 0.62) / 105;
      const band = Math.exp(-(across ** 2)) * (0.85 + 0.5 * cloud) - 0.75 * Math.exp(-((across + 0.12 + 0.35 * cloud) ** 2) * 9);
      const glow = (cx: number, cy: number, r: number) => Math.exp(-((x - cx) ** 2 + (y - cy) ** 2) / r ** 2) * (1 + 0.7 * cloud);
      const [red, blue] = [glow(236, 318, 30) + 0.35 * glow(262, 296, 64), glow(560, 330, 42)], b = Math.max(0, band);
      const i = (y * W + x) * 3;
      light[i] = 1.25 * b + 2.2 * red + 0.35 * blue;
      light[i + 1] = 1.02 * b + 0.5 * red + 0.5 * blue;
      light[i + 2] = 0.86 * b + 0.9 * red + 1.05 * blue;
    }
  }
  for (let n = 0; n < 1500; n++) {
    const [x, y] = [next() * W, next() * H], bright = 1.4 / (0.004 + next()) ** 0.92, warm = next() - 0.45;
    const colour = [1 + 0.7 * warm, 1, 1 - 0.7 * warm], reach = bright > 40 ? 5 : 3;
    for (let j = -reach; j <= reach; j++) {
      for (let i = -reach; i <= reach; i++) {
        const [px, py] = [Math.floor(x) + i, Math.floor(y) + j];
        if (px < 0 || py < 0 || px >= W || py >= H) continue;
        const v = bright * Math.exp(-((px - x) ** 2 + (py - y) ** 2) / 0.9);
        colour.forEach((k, c) => (light[(py * W + px) * 3 + c]! += k * v));
      }
    }
  }
  return light;
}

let light: Float32Array | undefined, noise: Float32Array | undefined;

/** Draws the sky as the mean of `photos` photos shows it. */
export function example(canvas: HTMLCanvasElement, photos: number) {
  light ??= sky();
  if (!noise) {
    const next = chance(5);
    noise = light.map(() => (next() + next() + next() + next() - 2) * 3.4);
  }
  if (canvas.width !== W) [canvas.width, canvas.height] = [W, H];
  const out = new Uint8ClampedArray(W * H * 4), grain = 1 / Math.sqrt(photos);
  for (let i = 0, j = 0; j < out.length; j += 4) {
    for (let c = 0; c < 3; c++, i++) out[j + c] = 255 * (0.1 + 0.9 * (Math.asinh(clamp(light[i]! + noise[i]! * grain, -3, 200) / 0.7) / 5.2));
    out[j + 3] = 255;
  }
  canvas.getContext("2d")!.putImageData(new ImageData(out, W), 0, 0);
}
