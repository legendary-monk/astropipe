// The star map over a picture: thin lines, few names, and more of both when the user zooms in.
// The worker finds the place on the sky. This file only draws.
import { spin } from "./frame";
import { Remote } from "./rpc";

/** Where a picture points. The app saves it as `sky.json` next to the picture. */
export type SkySolution = {
  width: number; height: number;
  camera: { f: number; cx: number; cy: number; k1: number; k2: number; k3?: number; k4?: number; k5?: number; k6?: number };
  rotation: [number, number, number][];
  mirrored: boolean;
  /** Right ascension and declination of the middle, then width and height, all in degrees. */
  centre: [number, number]; field: [number, number];
  /** Seconds of arc for one pixel. */
  scale: number;
  /** The top of the picture is this many degrees east of north. */
  angle: number;
  matched: number; tested: number; rms: number; chance: number; from_file: boolean;
  planets: { name: string; x: number; y: number }[];
  ground: number[] | null;
};

type Point = [number, number];
type Figure = { id: string; latin: string; english: string; rank: number; part: number; label: Point; lines: Point[][] };
type Line = { kind: "ra" | "dec" | "ecliptic" | "galactic"; label: string; points: Point[] };
type Thing = { id: string; name: string; kind: string; x: number; y: number; size: Point; mag: number | null };
/** All positions are pixels of the full picture without crop and turn. */
export type SkyChart = {
  width: number; height: number;
  constellations: Figure[];
  stars: { name: string; letter: string; x: number; y: number; mag: number }[];
  objects: Thing[];
  planets: { name: string; x: number; y: number }[];
  grid: Line[];
  circles: Line[];
};

export type Parts = { figures: boolean; names: boolean; objects: boolean; grid: boolean };
/** Part of the turned picture, from 0 to 1, and its quarter turns to the right. */
export type Pose = { crop: [number, number, number, number]; turn: number; tilt: number };

/** Size of the marks in an exported picture: a picture this wide looks like the screen. */
const NORMAL = 1300;
const MOST = 4096;
const limit = (v: number) => Math.min(1, Math.max(0, v));

type Box = [number, number, number, number];

/** True when a straight line goes through a box. */
function through([a, b]: [Point, Point], box: Box): boolean {
  let from = 0, to = 1;
  for (const k of [0, 1] as const) {
    const step = b[k] - a[k] || 1e-9;
    const ends = [(box[k] - a[k]) / step, (box[k + 2]! - a[k]) / step];
    from = Math.max(from, Math.min(...ends));
    to = Math.min(to, Math.max(...ends));
  }
  return from < to;
}

/** Names that do not cover each other, and stay off the lines of the figures where they can. */
class Labels {
  private boxes: Box[] = [];
  /** The lines of the figures. */
  lines: [Point, Point][] = [];
  constructor(private c: CanvasRenderingContext2D, private unit: number, private colour: string, private font: string) {}

  /** Keeps other names away from a mark. */
  block(x: number, y: number, r: number) {
    this.boxes.push([x - r, y - r, x + r, y + r]);
  }

  /** Writes a text at the first free place. Each place is the left middle, or the middle, of the text. */
  write(text: string, places: Point[], size: number, alpha: number, middle = false, spacing = 0): boolean {
    const { c, unit: u } = this;
    c.font = `${size * u}px ${this.font}`;
    // Older browsers do not space letters.
    if ("letterSpacing" in c) c.letterSpacing = `${spacing * u}px`;
    const w = c.measureText(text).width, h = size * u, pad = 3 * u;
    const free = places
      .map(([px, y]) => ({ x: middle ? px - w / 2 : px, y }))
      .map(({ x, y }) => ({ x, y, box: [x - pad, y - h / 2 - pad, x + w + pad, y + h / 2 + pad] as Box }))
      .filter(({ box }) => box[0] >= 0 && box[1] >= 0 && box[2] <= c.canvas.width && box[3] <= c.canvas.height)
      .filter(({ box }) => !this.boxes.some((b) => b[0] < box[2] && b[2] > box[0] && b[1] < box[3] && b[3] > box[1]));
    const best = free.find(({ box }) => !this.lines.some((l) => through(l, box))) ?? free[0];
    if (best) {
      const { x, y, box } = best;
      this.boxes.push(box);
      c.textBaseline = "middle";
      c.lineJoin = "round";
      // A soft dark edge keeps the text legible above a bright Milky Way.
      c.globalAlpha = 0.5 * alpha;
      c.strokeStyle = "#000";
      c.lineWidth = 2.6 * u;
      c.strokeText(text, x, y);
      c.globalAlpha = alpha;
      c.fillStyle = this.colour;
      c.fillText(text, x, y);
      return true;
    }
    return false;
  }
}

/** Draws the map. A canvas on the page gets as many pixels as the screen shows of it, so call this again after
 *  a change of the zoom. Any other canvas gets exactly `width` and `height`, for a saved picture. */
export function drawChart(canvas: HTMLCanvasElement, chart: SkyChart, width: number, height: number, pose: Pose, parts: Parts, english = false) {
  const shown = canvas.isConnected ? canvas.getBoundingClientRect().width : 0;
  const dense = globalThis.devicePixelRatio || 1;
  const k = shown ? Math.min((shown * dense) / width, MOST / Math.max(width, height)) : 1;
  canvas.width = Math.round(width * k);
  canvas.height = Math.round(height * k);
  const c = canvas.getContext("2d")!;
  const [w, h] = [canvas.width, canvas.height];
  /** One pixel of the page. */
  const u = shown ? w / shown : Math.max(w, h) / NORMAL;

  const style = getComputedStyle(canvas.isConnected ? canvas : document.documentElement);
  const value = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  const lines = value("--map-line", "#fff"), text = value("--map-text", "#f4f4f4"), marks = value("--map-object", "#cfcfcf");
  const font = value("--map-font", value("--font", "system-ui, sans-serif"));
  const labels = new Labels(c, u, text, font);

  const [l, t, r, b] = pose.crop, turn = ((pose.turn % 4) + 4) % 4;
  const at = ([px, py]: Point): Point => {
    const [x, y] = [(px + 0.5) / chart.width, (py + 0.5) / chart.height];
    const turned = ([[x, y], [1 - y, x], [1 - x, 1 - y], [y, 1 - x]] as Point[])[turn]!;
    const [a, d] = pose.tilt ? spin(turned, pose.tilt, turn % 2 ? [chart.height, chart.width] : [chart.width, chart.height]) : turned;
    return [((a - l) / (r - l)) * w, ((d - t) / (b - t)) * h];
  };
  const inside = ([x, y]: Point) => x >= 0 && y >= 0 && x <= w && y <= h;
  /** Canvas pixels for one pixel of the picture. */
  const zoom = w / (r - l) / (turn % 2 ? chart.height : chart.width);
  /** How much of the full picture's width the page shows in its pixels. 1 is a normal window. */
  const detail = Math.log2((zoom * Math.max(chart.width, chart.height)) / u / 900);

  /** A light line on a soft dark one, so it shows on every background. */
  const stroke = (path: Path2D, wide: number, alpha: number, colour: string, dash: number[] = []) => {
    c.lineCap = "butt";
    c.setLineDash(dash.map((d) => d * u));
    c.globalAlpha = 0.28 * alpha;
    c.strokeStyle = "#000";
    c.lineWidth = (wide + 1.6) * u;
    c.stroke(path);
    c.globalAlpha = alpha;
    c.strokeStyle = colour;
    c.lineWidth = wide * u;
    c.stroke(path);
    c.setLineDash([]);
  };
  const trace = (path: Path2D, points: Point[]) => points.map(at).forEach(([x, y], i) => (i ? path.lineTo(x, y) : path.moveTo(x, y)));

  if (parts.grid) {
    const grid = new Path2D(), circles = new Path2D();
    chart.grid.forEach((g) => trace(grid, g.points));
    chart.circles.forEach((g) => trace(circles, g.points));
    stroke(grid, 0.6, 0.3, lines);
    stroke(circles, 0.9, 0.5, lines, [1.5, 4]);
  }

  if (parts.figures) {
    const GAP = 5;
    // Faint constellations step back until the user comes closer.
    for (const rank of [1, 2, 3]) {
      const path = new Path2D();
      for (const f of chart.constellations.filter((f) => f.rank === rank)) {
        for (const line of f.lines) {
          const points = line.map(at);
          points.slice(1).forEach((p, i) => labels.lines.push([points[i]!, p]));
          // The line leaves the star free. A line that ends at the edge has no star there.
          const edge = ([x, y]: Point) => x < 1 || y < 1 || x > chart.width - 2 || y > chart.height - 2;
          const length = points.slice(1).reduce((s, p, i) => s + Math.hypot(p[0] - points[i]![0], p[1] - points[i]![1]), 0);
          const gap = Math.min(GAP * u, 0.25 * length);
          if (!edge(line[0]!)) shorten(points, gap);
          points.reverse();
          if (!edge(line.at(-1)!)) shorten(points, gap);
          points.forEach((p, i) => (i ? path.lineTo(...p) : path.moveTo(...p)));
        }
      }
      stroke(path, 1, limit(0.78 - 0.14 * rank + 0.1 * detail), lines);
    }
  }

  // Planets are rare, so they get the best places.
  for (const p of chart.planets) {
    const [x, y] = at([p.x, p.y]);
    if (!inside([x, y])) continue;
    const ring = new Path2D();
    ring.arc(x, y, 8 * u, 0, 7);
    stroke(ring, 1, 0.9, text);
    labels.block(x, y, 8 * u);
    labels.write(p.name, [[x + 13 * u, y], [x - (13 + 7 * p.name.length) * u, y]], 13, 1);
  }

  if (parts.names) {
    const bright = chart.stars.filter((s) => s.mag < 2.5).map((s) => at([s.x, s.y]));
    bright.forEach(([x, y]) => labels.block(x, y, 4 * u));
    for (const f of [...chart.constellations].sort((a, b) => a.rank - b.rank)) {
      const small = f.rank === 3 && detail < 0.3;
      if (f.part < 0.2 || small) continue;
      const usual = at(f.label), points = f.lines.flat().map(at).filter(inside);
      if (!points.length) continue;
      const step = 20 * u;
      const mean: Point = [points.reduce((s, p) => s + p[0], 0) / points.length, points.reduce((s, p) => s + p[1], 0) / points.length];
      const around = [usual, mean].flatMap(([x, y]) =>
        [[0, 0], [0, -1], [0, 1], [-2, 0], [2, 0], [0, -2], [0, 2], [-3, -1.5], [3, -1.5], [-3, 1.5], [3, 1.5], [0, -4], [0, 4]].map(
          ([a, b]): Point => [x + a! * step, y + b! * step]));
      labels.write(english ? f.english : f.latin, around, 17 - 1.5 * f.rank, 0.85 - 0.1 * f.rank, true, 1.2);
    }
  }

  const beside = (x: number, y: number, r: number, text: string): Point[] => {
    c.font = `${12 * u}px ${font}`;
    if ("letterSpacing" in c) c.letterSpacing = "0px";
    const w = c.measureText(text).width;
    return [[x + r, y], [x + 0.7 * r, y - 0.7 * r - 4 * u], [x + 0.7 * r, y + 0.7 * r + 4 * u], [x - r - w, y],
      [x - 0.7 * r - w, y - 0.7 * r - 4 * u], [x - 0.7 * r - w, y + 0.7 * r + 4 * u]];
  };
  const stars = () => {
    const faintest = 1.7 + 1.1 * detail;
    for (const s of chart.stars) {
      const letters = !s.name || (detail > 2 && s.mag > 3);
      const alpha = limit((faintest - s.mag - (letters ? 1.5 : 0)) / 0.5 + 0.3);
      const p = at([s.x, s.y]);
      if (alpha <= 0.3 || !inside(p)) continue;
      const name = letters ? s.letter.split(" ")[0]! : s.name;
      labels.write(name, beside(...p, 8 * u, name), 12, 0.8 * alpha);
    }
  };
  const things = () => {
    const faintest = 5.2 + 1.3 * detail;
    const list = chart.objects.map((o) => ({ ...o, p: at([o.x, o.y]), r: (Math.sqrt(o.size[0] * o.size[1]) / 2) * zoom }));
    // An object that is large in this view counts more than its magnitude.
    const weight = (o: (typeof list)[number]) => Math.min(o.mag ?? 9, 9) - Math.min(4, Math.max(0, Math.log2(o.r / u / 5))) - (o.name ? 0.7 : 0);
    for (const o of list.sort((a, b) => weight(a) - weight(b))) {
      const alpha = limit((faintest - weight(o)) / 0.6 + 0.3);
      if (alpha <= 0.3 || !inside(o.p) || o.r > 0.35 * Math.max(w, h)) continue;
      const [x, y] = o.p, r = Math.max(o.r, 5 * u);
      stroke(mark(o.kind, x, y, r, u), 0.9, 0.7 * alpha, marks, o.kind === "cluster" || o.kind === "stars" ? [2, 3] : []);
      if (r < 40 * u) labels.block(x, y, 0.7 * r);
      if (parts.names) {
        const name = o.name || o.id;
        labels.write(name, beside(x, y, r + 5 * u, name), 11.5, 0.75 * alpha);
      }
    }
  };
  if (parts.names) stars();
  if (parts.objects) things();
  if (parts.grid) gridLabels(chart, at, labels, w, h, u);
  c.globalAlpha = 1;
}

/** Takes a length off the start of a line. */
function shorten(points: Point[], length: number) {
  while (points.length > 1) {
    const [[x, y], [a, b]] = points as [Point, Point];
    const far = Math.hypot(a - x, b - y);
    if (far > length) {
      points[0] = [x + ((a - x) * length) / far, y + ((b - y) * length) / far];
      return;
    }
    length -= far;
    points.shift();
  }
}

/** The signs of printed star atlases. */
function mark(kind: string, x: number, y: number, r: number, u: number): Path2D {
  const p = new Path2D(), tick = Math.min(r, 6 * u);
  if (kind === "nebula" || kind === "dark" || kind === "remnant") {
    // Corners of a square, so the nebula itself stays free.
    for (const [a, b] of [[-1, -1], [1, -1], [1, 1], [-1, 1]] as Point[]) {
      p.moveTo(x + a * r, y + b * (r - tick));
      p.lineTo(x + a * r, y + b * r);
      p.lineTo(x + a * (r - tick), y + b * r);
    }
    return p;
  }
  p.arc(x, y, r, 0, 7);
  if (kind === "globular" || kind === "planetary") {
    for (const [a, b] of [[0, -1], [1, 0], [0, 1], [-1, 0]] as Point[]) {
      p.moveTo(x + a * r, y + b * r);
      p.lineTo(x + a * (r + (kind === "planetary" ? tick : -tick)), y + b * (r + (kind === "planetary" ? tick : -tick)));
    }
  }
  return p;
}

/** Hours and degrees at the places where the lines meet the edge. */
function gridLabels(chart: SkyChart, at: (p: Point) => Point, labels: Labels, w: number, h: number, u: number) {
  const seen = new Set<string>();
  for (const line of [...chart.grid, ...chart.circles]) {
    const points = line.points.map(at).filter(([x, y]) => x >= 0 && y >= 0 && x <= w && y <= h);
    if (points.length < 2 || seen.has(line.label)) continue;
    const reach = 22 * u;
    const ends = [points[0]!, points.at(-1)!].map(([x, y]): Point => [Math.min(w - reach, Math.max(reach, x)), Math.min(h - 11 * u, Math.max(11 * u, y))]);
    const inner = points[Math.floor(points.length / 3)]!;
    const circle = line.kind === "ecliptic" || line.kind === "galactic";
    if (labels.write(line.label, circle ? [[inner[0], inner[1] - 11 * u], [inner[0], inner[1] + 11 * u], inner] : ends, 10.5, 0.6, true)) seen.add(line.label);
  }
}

/** What the picture shows, in one sentence. */
export function describe(s: SkySolution, chart: SkyChart): string {
  const names = chart.constellations.filter((f) => f.part > 0.3).map((f) => f.latin);
  const [ra, dec] = s.centre, minutes = Math.round(ra * 4);
  const place = `${Math.floor(minutes / 60) % 24} h ${minutes % 60} min, ${dec < 0 ? "−" : "+"}${Math.abs(dec).toFixed(1)}°`;
  const size = s.field.map((f) => f.toFixed(f < 10 ? 1 : 0)).join(" × ");
  return `${names.length ? `${names.join(", ")}. ` : ""}Centre ${place}, field ${size}°${s.mirrored ? ", mirrored" : ""}.`;
}

/** The star map of the open picture. */
export const starmap = {
  solution: undefined as SkySolution | undefined,
  chart: undefined as SkyChart | undefined,
  /** English names of the constellations instead of Latin ones. */
  english: false,

  /** `header` is the header of the full picture (`master`), and `measured` the folder of the measurement of a
   *  session. Uses the saved answer when there is one. Throws an error with a text for the user. `signal` ends the
   *  search when the user leaves the picture, so its map cannot come to the next picture. */
  async solve(dir: string, header: string, measured: string | undefined, signal: AbortSignal): Promise<void> {
    this.solution = this.chart = undefined;
    // The memory of a worker never shrinks, so the full picture gets its own one.
    const worker = new Remote();
    const stop = () => worker.close();
    signal.addEventListener("abort", stop);
    try {
      const solution = await worker.call("findSky", dir, header, measured);
      const chart = await worker.call("skyChart", solution);
      signal.throwIfAborted();
      [this.solution, this.chart] = [solution, chart];
    } finally {
      signal.removeEventListener("abort", stop);
      worker.close();
    }
  },

  draw(canvas: HTMLCanvasElement, width: number, height: number, pose: Pose, parts: Parts) {
    if (this.chart) drawChart(canvas, this.chart, width, height, pose, parts, this.english);
  },
};
