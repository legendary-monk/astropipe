// The tone functions of the core, for the charts and the colour picker.
import { quantile } from "./charts";
import type { Counts } from "./charts";
import { clamp } from "./dom";
import { CURVES, arcsinh } from "./layers";
import type { Curves, Pass, Point } from "./layers";
import type { Levels } from "./tools";

export type Tone = "black" | "grey" | "white";
/** Brightness that a picked sky and a picked white receive. */
const TARGET = { black: 0.06, white: 0.95 };
/** Smallest distance between the black point and the white point. */
export const GAP = 0.002;

/** Midtones follow a hyperbola: `middle` becomes half as bright as white. */
export function level(v: number, [black, middle, white]: Levels): number {
  const x = clamp((v - black) / Math.max(0.001, white - black));
  const m = clamp(middle, 0.001, 0.999);
  return ((m - 1) * x) / ((2 * m - 1) * x - m);
}

/** A smooth curve through the points. It never overshoots. */
export function curve(points: Point[]): (v: number) => number {
  const p = [...points].sort((a, b) => a[0] - b[0]);
  const slope = p.slice(1).map((q, i) => (q[1] - p[i]![1]) / Math.max(1e-6, q[0] - p[i]![0]));
  const bend = p.map((_, i) => {
    if (i === 0 || i === p.length - 1) return slope[Math.min(i, slope.length - 1)] ?? 0;
    const [a, b] = [slope[i - 1]!, slope[i]!];
    return a * b <= 0 ? 0 : (2 * a * b) / (a + b);
  });
  return (v) => {
    const [first, last] = [p[0], p[p.length - 1]];
    if (!first || !last) return v;
    if (v <= first[0]) return first[1];
    if (v >= last[0]) return last[1];
    let i = 0;
    while (p[i + 1]![0] <= v) i++;
    const [[x0, y0], [x1, y1]] = [p[i]!, p[i + 1]!];
    const step = x1 - x0, t = (v - x0) / step, t2 = t * t, t3 = t2 * t;
    const y = (2 * t3 - 3 * t2 + 1) * y0 + (t3 - 2 * t2 + t) * step * bend[i]! + (3 * t2 - 2 * t3) * y1 + (t3 - t2) * step * bend[i + 1]!;
    return Math.min(1, Math.max(0, y));
  };
}

/** The generalised hyperbolic stretch of D. Payne and M. Cranfield. */
function hyperbolic({ amount, focus: b, centre, low, high }: Extract<Pass, { kind: "hyperbolic" }>): (v: number) => number {
  const d = Math.expm1(amount);
  if (d < 1e-9) return (v) => v;
  const rise = (u: number) => {
    if (Math.abs(b) < 1e-4) return 1 - Math.exp(-d * u);
    if (Math.abs(b + 1) < 1e-4) return Math.log1p(d * u);
    return b < 0 ? (1 - (1 - b * d * u) ** ((b + 1) / b)) / (b + 1) : 1 - (1 + b * d * u) ** (-1 / b);
  };
  const slope = (u: number) => {
    if (Math.abs(b) < 1e-4) return d * Math.exp(-d * u);
    return b < 0 ? d * (1 - b * d * u) ** (1 / b) : d * (1 + b * d * u) ** (-(1 + b) / b);
  };
  const side = (u: number, edge: number) => (u <= edge ? rise(u) : rise(edge) + slope(edge) * (u - edge));
  const whole = (v: number) => (v < centre ? -side(centre - v, centre - Math.min(low, centre)) : side(v - centre, Math.max(high, centre) - centre));
  const [start, end] = [whole(0), whole(1)];
  return (v) => (whole(v) - start) / (end - start);
}

/** What a pass makes of a brightness in one colour. */
export function tone(e: Pass, colour: number): (v: number) => number {
  if (e.kind === "hyperbolic") return hyperbolic(e);
  if (e.kind === "curves") {
    const [all, own] = [curve(e.points[0]), curve(e.points[colour + 1]!)];
    return (v) => all(own(v));
  }
  const [dark, bright] = e.out;
  return (v) => dark + (bright - dark) * level(level(v, e.points[colour + 1]!), e.points[0]!);
}

/** Input that a rising function turns into this output. */
function before(f: (v: number) => number, to: number): number {
  let [low, high] = [0, 1];
  for (let i = 0; i < 30; i++) {
    const v = (low + high) / 2;
    if (f(v) < to) low = v;
    else high = v;
  }
  return high;
}

/** Changes a pass so that the picked colour becomes dark and neutral, grey, or white. For a
 *  hyperbolic stretch the picked brightness becomes the centre. */
export function pick(e: Pass, colour: number[], to: Tone): Pass {
  if (e.kind === "hyperbolic") {
    const centre = clamp((colour[0]! + colour[1]! + colour[2]!) / 3);
    return { ...e, centre, low: Math.min(e.low, centre), high: Math.max(e.high, centre) };
  }
  // The change for all colours comes after the single colours, so the target goes back through it.
  const all = e.kind === "curves" ? curve(e.points[0]) : (v: number) => level(v, e.points[0]!);
  const own = colour.map((v, c) => (e.kind === "curves" ? curve(e.points[c + 1]!)(v) : level(v, e.points[c + 1]!)));
  const goal = to === "grey" ? (own[0]! + own[1]! + own[2]!) / 3 : before(all, TARGET[to]);
  if (e.kind === "curves") {
    const points = e.points.map((p, i): Point[] => {
      if (i === 0) return p;
      const v = clamp(colour[i - 1]!, 0.0005, 0.999);
      const rest = p.filter((q) => q[0] === 0 || q[0] === 1 || Math.abs(q[0] - v) > 0.002);
      return [...rest, [v, goal] as Point].sort((a, b) => a[0] - b[0]);
    }) as Curves;
    return { ...e, points };
  }
  return { ...e, points: e.points.map((p, i): Levels => {
    if (i === 0) return p;
    const v = colour[i - 1]!;
    let [black, middle, white] = p;
    if (to === "grey") {
      const x = (v - black) / (white - black);
      if (x > 0 && x < 1 && goal > 0 && goal < 1) middle = midtone(x, goal);
    } else {
      // Where the target lies before the midtones change.
      const x = level(goal, [0, 1 - middle, 1]);
      if (to === "black") black = clamp((v - x * white) / (1 - x), 0, white - GAP);
      else white = clamp(black + (v - black) / x, black + GAP, 1);
    }
    return [black, middle, white];
  }) };
}

/** Midtone that turns brightness `x` into `to`. */
const midtone = (x: number, to: number) => clamp((x * (1 - to)) / (x + to - 2 * x * to), 0.001, 0.999);

/** Black point of each colour at the foot of its peak. */
const feet = (below: Counts) => [0, 1, 2].map((c) => {
  const [low, middle] = [quantile(below, c, 0.02), quantile(below, c, 0.5)];
  return Math.max(0, low - 0.6 * (middle - low));
});

/** A careful step for each kind. Levels bring the sky back to a dark neutral grey, so that the next
 *  pass has room to lift the faint light again. */
export function automatic(e: Pass, below: Counts): Pass {
  const black = feet(below);
  if (e.kind === "levels") {
    // A picture as recorded is still dark. There the step has to bring the light first.
    if ([0, 1, 2].every((c) => quantile(below, c, 0.5) < TARGET.black / 2)) return { ...fullStretch(below, 0.1), keep: e.keep };
    const kept = black.map((v, c) => clamp((quantile(below, c, 0.5) - TARGET.black) / (1 - TARGET.black), 0, v));
    return { ...e, points: [[0, 0.5, 1], ...kept.map((v): Levels => [v, 0.5, 1])] };
  }
  if (e.kind === "curves") return { ...e, points: [arcsinh(10), ...black.map((v): Point[] => [[v, 0], [1, 1]])] as Curves };
  const sky = Math.max(0.0005, (quantile(below, 0, 0.5) + quantile(below, 1, 0.5) + quantile(below, 2, 0.5)) / 3);
  return { ...e, amount: clamp(Math.log(1 + 0.6 / sky), 0.5, 5), focus: 4, centre: sky, low: 0, high: 1 };
}

/** The whole stretch in one pass, up to the brightness `to` of the sky. The black points make the sky
 *  neutral, and one midtone for all colours brings the light. A midtone of each colour would also
 *  change the colours of stars and nebulae. */
export function fullStretch(below: Counts, to = 0.16): Pass {
  const skies = [0, 1, 2].map((c) => quantile(below, c, 0.5));
  // What stays of the sky above the black points.
  const wide = feet(below).reduce((sum, v, c) => sum + (skies[c]! - v) / 3, 0);
  const rest = Math.max(1e-4, Math.min(wide, ...skies));
  return { kind: "levels", points: [[0, midtone(rest, to), 1], ...skies.map((v): Levels => [Math.max(0, v - rest), 0.5, 1])], out: [0, 1], keep: true };
}

export const LEVELS: [string, Levels][] = [
  ["No change", [0, 0.5, 1]], ["Lighter midtones", [0, 0.38, 1]], ["Much lighter midtones", [0, 0.2, 1]],
  ["Darker midtones", [0, 0.62, 1]], ["Brighter highlights", [0, 0.5, 0.85]],
];

/** Settings of a pass in a few words. */
export function describe(e: Pass): string {
  const n = (v: number) => String(Math.round(v * 2550) / 10);
  if (e.kind === "hyperbolic") return `Strength ${e.amount.toFixed(1)} at ${n(e.centre)}`;
  if (e.kind === "curves") {
    const text = e.points.map((p) => JSON.stringify(p));
    const known = CURVES.find(([, p]) => JSON.stringify(p) === text[0])?.[0];
    const single = text.slice(1).some((p) => p !== "[[0,0],[1,1]]") ? ", RGB" : "";
    return (known ?? `${e.points[0].length} points`) + single;
  }
  const [black, middle, white] = e.points[0]!;
  const single = e.points.slice(1).some((p) => JSON.stringify(p) !== "[0,0.5,1]");
  return `${n(black)} / ${gamma(middle).toFixed(2)} / ${n(white)}${single ? ", RGB" : ""}`;
}

/** Midtone as other editors write it: 1 changes nothing, higher values are lighter. */
export const gamma = (middle: number) => -Math.log2(middle);
export const fromGamma = (g: number) => 0.5 ** clamp(g, 0.02, 9.96);
