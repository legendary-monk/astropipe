// Colours in OKLCh (Björn Ottosson, 2020), only for the display. The core does the work on the picture.
import { isGrey } from "./layers";
import type { Lch, Picked } from "./layers";

/** Red, green and blue on the screen, from 0 to 255. */
export function rgbOf([l, c, h]: Lch): [number, number, number] {
  const [a, b] = [c * Math.cos((h * Math.PI) / 180), c * Math.sin((h * Math.PI) / 180)];
  const [x, y, z] = [l + 0.3963377774 * a + 0.2158037573 * b, l - 0.1055613458 * a - 0.0638541728 * b, l - 0.0894841775 * a - 1.291485548 * b].map((v) => v ** 3) as Lch;
  const light = [4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z, -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z, -0.0041960863 * x - 0.7034186147 * y + 1.707614701 * z];
  return light.map((v) => Math.round(255 * Math.min(1, Math.max(0, v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055)))) as Lch;
}

const HUES: [number, string][] = [[12, "Pink"], [45, "Red"], [80, "Orange"], [118, "Yellow"], [162, "Green"], [215, "Cyan"], [282, "Blue"], [318, "Violet"], [350, "Magenta"], [360, "Pink"]];

/** For example "Red, hue 20\u00b0". */
export function nameOf(at: Lch, noise = 0): string {
  if (at[0] > 0.985 && at[1] < 0.01) return "White";
  if (isGrey({ at, noise })) return at[0] < 0.12 ? "Black" : "Almost grey";
  const hue = Math.round(at[2]) % 360;
  return `${HUES.find(([to]) => hue < to)![1]}, hue ${hue}\u00b0`;
}

/** For example "R 119 G 76 B 69". */
export function readout(at: Lch): string {
  const [r, g, b] = rgbOf(at);
  return `R ${r} G ${g} B ${b}`;
}

/** The picked colour after its sliders, as in the core. */
export function changed({ at: [l, c, h], saturation, brightness, hue, warmth = 0, tint = 0 }: Picked): Lch {
  const to = Math.min(1, l * (1 + 0.5 * brightness)), k = Math.min(1, 3 * to), turn = ((h + hue) * Math.PI) / 180;
  const strength = c * (1 + saturation * (saturation > 0 ? 2 : 1));
  const a = strength * Math.cos(turn) + k * (0.045 * warmth + 0.078 * tint), b = strength * Math.sin(turn) + k * (0.078 * warmth - 0.045 * tint);
  return [to, Math.hypot(a, b), ((Math.atan2(b, a) * 180) / Math.PI + 360) % 360];
}

/** The colours that lie along a slider, from left to right, as a background. */
export function along(key: string, { at: [, , h], hue }: Picked): string | undefined {
  const steps = (n: number, f: (t: number) => Lch) => `linear-gradient(90deg, ${Array.from({ length: n + 1 }, (_, i) => `rgb(${rgbOf(f(i / n)).join(" ")})`).join(", ")})`;
  return ({
    hue: () => steps(18, (t) => [0.72, 0.13, (h + 360 * t + 180) % 360]),
    saturation: () => steps(4, (t) => [0.7, 0.16 * t, (h + hue + 360) % 360]),
    warmth: () => steps(4, (t) => [0.7, 0.13 * Math.abs(2 * t - 1), t < 0.5 ? 240 : 60]),
    tint: () => steps(4, (t) => [0.7, 0.13 * Math.abs(2 * t - 1), t < 0.5 ? 150 : 330]),
  } as Record<string, () => string>)[key]?.();
}
