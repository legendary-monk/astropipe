// Star trails around the pole. Their length shows the progress, and each rejected photo
// leaves a gap, as a missing exposure does in a real star trail picture.

const COLOURS = ["#c4d6ff", "#e6ecff", "#fff6e6", "#ffdcae", "#ffbf85"]; // Hot to cool stars.
const START = -2.2;

/** Repeatable values from 0 to 1. */
const chance = (n: number) => (Math.sin(n * 127.1) * 43758.5453) % 1 + ((Math.sin(n * 127.1) * 43758.5453) % 1 < 0 ? 1 : 0);

/** `share` goes from 0 to 1. `gaps` are positions from 0 to 1. */
export function drawTrails(canvas: HTMLCanvasElement, share: number, gaps: number[] = []) {
  const scale = Math.min(devicePixelRatio, 3);
  const [w, h] = [canvas.clientWidth, canvas.clientHeight];
  if (!w) return;
  [canvas.width, canvas.height] = [w * scale, h * scale];
  const g = canvas.getContext("2d")!;
  g.scale(scale, scale);
  g.lineCap = "round";
  const [px, py] = [w * 0.68, h * 0.6];
  const turn = 0.03 + share * (Math.PI * 2 - 0.03);
  for (let i = 0; i < 90; i++) {
    const r = 5 + Math.sqrt(chance(i)) * Math.hypot(w, h) * 0.8;
    const from = START + chance(i + 200) * Math.PI * 2;
    const bright = chance(i + 400) ** 3;
    g.strokeStyle = COLOURS[Math.floor(chance(i + 600) * COLOURS.length)]!;
    g.globalAlpha = 0.25 + 0.75 * bright;
    g.lineWidth = 0.7 + 1.5 * bright;
    let at = from;
    for (const gap of [...gaps, 1.1]) {
      const to = from + Math.min(turn, gap * Math.PI * 2);
      if (to > at) {
        g.beginPath();
        g.arc(px, py, r, at, to);
        g.stroke();
      }
      if (gap * Math.PI * 2 > turn) break;
      at = to + 0.05 + 3 / r;
    }
  }
}
