// Draws histograms and curves.
export const BINS = 1 << 14;
/** Pixels per brightness step, for red, green and blue in turn. */
export type Counts = Uint32Array;
export const empty = (): Counts => new Uint32Array(3 * BINS);

/** For all colours, then red, green and blue. */
export const LINES = ["#ffffff", "#ff7466", "#5fd884", "#74a7ff"];
const FILLS = ["#b8443c", "#3b9a55", "#3f6cc4"];

/** The part of the brightness range that a chart shows. */
export type Span = { from: number; size: number };

/** Prepares a canvas for its size on the screen. */
export function surface(canvas: HTMLCanvasElement): { c: CanvasRenderingContext2D; w: number; h: number } | undefined {
  const { clientWidth: w, clientHeight: h } = canvas, k = devicePixelRatio || 1;
  if (!w || !h) return;
  const [pw, ph] = [Math.round(w * k), Math.round(h * k)];
  if (canvas.width !== pw || canvas.height !== ph) [canvas.width, canvas.height] = [pw, ph];
  const c = canvas.getContext("2d")!;
  c.setTransform(k, 0, 0, k, 0, 0);
  c.clearRect(0, 0, w, h);
  return { c, w, h };
}

/** Pixels per column of the chart. */
function columns(counts: Counts, colour: number, w: number, span: Span): Float64Array {
  const n = Math.max(1, Math.round(w)), out = new Float64Array(n), k = (span.size * BINS) / n;
  let at = span.from * BINS;
  for (let i = 0; i < n; i++, at += k) {
    const first = Math.floor(at), last = Math.max(first + 1, Math.floor(at + k));
    let sum = 0;
    for (let b = first; b < last && b < BINS; b++) sum += counts[colour * BINS + b]!;
    // A column can be narrower than one step.
    out[i] = sum * (k / (last - first));
  }
  return out;
}

export type Style = { channel: number; span: Span; log: boolean; alpha?: number; outline?: Counts };

export function histogram(c: CanvasRenderingContext2D, w: number, h: number, counts: Counts, { channel, span, log, alpha = 1, outline }: Style) {
  const colours = channel ? [channel - 1] : [0, 1, 2];
  const scale = (all: Float64Array[]) => {
    // Burnt-out and black pixels stand in one column each, and would flatten the rest.
    const top = Math.max(1e-9, ...all.map((v) => [...v.slice(1, -1)].sort((a, b) => b - a)[2] ?? 1)) * 1.06;
    return (v: number) => h - (log ? Math.log1p(v) / Math.log1p(top) : v / top) * (h - 6);
  };
  const bars = colours.map((i) => columns(counts, i, w, span));
  const y = scale(bars);
  c.save();
  c.beginPath();
  c.rect(0, 0, w, h);
  c.clip();
  c.globalAlpha = alpha;
  c.globalCompositeOperation = channel ? "source-over" : "lighter";
  bars.forEach((own, j) => {
    c.fillStyle = FILLS[colours[j]!]!;
    c.beginPath();
    c.moveTo(0, h);
    own.forEach((v, i) => c.lineTo(i + 0.5, y(v)));
    c.lineTo(w, h);
    c.fill();
  });
  if (outline) {
    const sum = colours.map((i) => columns(outline, i, w, span)).reduce((a, b) => a.map((v, i) => v + b[i]!));
    const oy = scale([sum]);
    c.globalAlpha = 0.9;
    c.globalCompositeOperation = "source-over";
    c.beginPath();
    sum.forEach((v, i) => c.lineTo(i + 0.5, Math.min(h - 0.5, oy(v))));
    // The dark edge keeps the line visible in front of the white bars.
    for (const [colour, width] of [["#000", 4], ["#f4f4f4", 1.5]] as const) {
      c.strokeStyle = colour;
      c.lineWidth = width;
      c.stroke();
    }
  }
  c.restore();
}

export function grid(c: CanvasRenderingContext2D, w: number, h: number, parts: number) {
  c.strokeStyle = "#ffffff24";
  c.lineWidth = 1;
  c.beginPath();
  for (let i = 1; i < parts; i++) {
    const x = Math.round((w * i) / parts) + 0.5, y = Math.round((h * i) / parts) + 0.5;
    c.moveTo(x, 0);
    c.lineTo(x, h);
    c.moveTo(0, y);
    c.lineTo(w, y);
  }
  c.stroke();
}

export function line(c: CanvasRenderingContext2D, w: number, h: number, span: Span, f: (v: number) => number, colour: string, width: number) {
  c.strokeStyle = colour;
  c.lineWidth = width;
  c.beginPath();
  for (let x = 0; x <= w; x++) c.lineTo(x, h - f(span.from + (x / w) * span.size) * h);
  c.stroke();
}

// ------------------------------------------------------------------------------ measurements

const steps = (counts: Counts, colour: number) => counts.subarray(colour * BINS, (colour + 1) * BINS);

/** Brightness below which this share of the pixels lies. Burnt-out and black pixels count too. */
export function quantile(counts: Counts, colour: number, share: number): number {
  const own = steps(counts, colour);
  const end = own.reduce((a, b) => a + b, 0) * share;
  let sum = 0, i = 0;
  while (i < BINS - 1 && (sum += own[i]!) <= end) i++;
  return i / BINS;
}

/** Share of the pixels without light, and of the burnt-out ones. */
export function lost(counts: Counts): [number, number] {
  const all = counts.reduce((a, b) => a + b, 0) || 1;
  const sum = (at: number) => [0, 1, 2].reduce((s, c) => s + counts[c * BINS + at]!, 0) / all;
  return [sum(0), sum(BINS - 1)];
}
