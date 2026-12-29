// Colours in OKLCh (Björn Ottosson, 2020), only for the display. The core does the work on the picture.
import type { Lch } from "./layers";

/** Red, green and blue on the screen, from 0 to 255. */
export function rgbOf([l, c, h]: Lch): [number, number, number] {
  const [a, b] = [c * Math.cos((h * Math.PI) / 180), c * Math.sin((h * Math.PI) / 180)];
  const [x, y, z] = [l + 0.3963377774 * a + 0.2158037573 * b, l - 0.1055613458 * a - 0.0638541728 * b, l - 0.0894841775 * a - 1.291485548 * b].map((v) => v ** 3) as Lch;
  const light = [4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z, -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z, -0.0041960863 * x - 0.7034186147 * y + 1.707614701 * z];
  return light.map((v) => Math.round(255 * Math.min(1, Math.max(0, v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055)))) as Lch;
}

/** For example "R 119 G 76 B 69 · Hue 30° · Colour 0.060". */
export function readout(at: Lch): string {
  const [r, g, b] = rgbOf(at);
  return `R ${r} G ${g} B ${b} \u00b7 Hue ${Math.round(at[2]) % 360}\u00b0 \u00b7 Colour ${at[1].toFixed(3)}`;
}
