// The screen while the app works: the picture grows in the middle, and the measured values of all
// photos stand around it.
import { surface } from "./charts";
import { $, clamp, element } from "./dom";
import { INK, clock, lane, markAt, place, range, ticks } from "./plot";
import type { Small, Watch } from "./session";
import type { Photo } from "./store";

const percent = (v: number, digits = 0) => `${(v * 100).toFixed(digits)} %`;
/** What the marks below the picture show. */
const LANES = [
  { id: "width", name: "star width", of: (p: Photo) => p.width, text: (p: Photo) => `${p.width.toFixed(2)} px` },
  { id: "sky", name: "sky", of: (p: Photo) => p.sky, text: (p: Photo) => percent(p.sky, 1) },
  { id: "weight", name: "weight", of: (p: Photo) => p.weight, text: (p: Photo) => (p.weight ? percent(p.weight) : "") },
] as const;

/** Draws a small linear picture. The curve depends only on the noise of one photo, so the grain
 *  that disappears is the real one. */
export function develop(canvas: HTMLCanvasElement, { width, height, rgb, noise, colour: { wb, to_srgb } }: Small, stars: [number, number][] = []) {
  const unit = noise || 1e-4, STEPS = 40, LOW = -4, HIGH = 500, SOFT = 0.7, SKY = 0.1;
  const curve = new Uint8ClampedArray((HIGH - LOW) * STEPS + 1).map((_, i) => 255 * (SKY + ((1 - SKY) * Math.asinh((i / STEPS + LOW) / SOFT)) / Math.asinh(260 / SOFT)));
  const k = wb.map((v) => v / wb[1]! / unit), out = new Uint8ClampedArray(width * height * 4);
  const m = to_srgb ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  for (let i = 0, j = 0; j < out.length; i += 3, j += 4) {
    const [r, g, b] = [rgb[i]! * k[0]!, rgb[i + 1]! * k[1]!, rgb[i + 2]! * k[2]!];
    for (let c = 0; c < 3; c++) out[j + c] = curve[((clamp(m[c]![0]! * r + m[c]![1]! * g + m[c]![2]! * b, LOW, HIGH) - LOW) * STEPS) | 0]!;
    out[j + 3] = 255;
  }
  if (canvas.width !== width || canvas.height !== height) [canvas.width, canvas.height] = [width, height];
  const c = canvas.getContext("2d")!;
  c.putImageData(new ImageData(out, width), 0, 0);
  // The stars that the app has found in this photo.
  c.strokeStyle = "#ffffffb0";
  c.lineWidth = width / 900;
  for (const [x, y] of stars) {
    c.beginPath();
    c.arc(x * width, y * height, width / 130, 0, 7);
    c.stroke();
  }
}

export class LiveView implements Watch {
  private photos: (Photo | undefined)[] = [];
  /** Stacking order, and how far it is. */
  private order: number[] = [];
  private done = 0;
  private second = false;
  /** The newest photo, and the one that the user points at. */
  private last = -1;
  private chosen: number | undefined;
  private path: Float64Array | undefined;
  /** Noise against the number of photos. */
  private falls: [number, number][] = [];
  private frame = 0;

  constructor() {
    const scale = $("scale");
    const point = (e: PointerEvent) => {
      const b = scale.getBoundingClientRect();
      this.choose(markAt((e.clientX - b.left) / b.width, this.photos.length));
    };
    scale.onpointerdown = (e) => {
      if (e.pointerType !== "mouse") scale.setPointerCapture(e.pointerId);
      point(e);
    };
    scale.onpointermove = (e) => (e.pointerType === "mouse" || e.buttons) && point(e);
    scale.onpointerup = scale.onpointercancel = (e) => e.pointerType !== "mouse" && this.choose(undefined);
    scale.onpointerleave = (e) => e.pointerType === "mouse" && this.choose(undefined);
    scale.onblur = () => this.choose(undefined);
    scale.onkeydown = (e) => {
      const n = this.photos.length, at = this.chosen ?? this.last;
      const to = { ArrowLeft: at - 1, ArrowRight: at + 1, PageDown: at - 10, PageUp: at + 10, Home: 0, End: n - 1 }[e.key];
      if (to === undefined || !n) return;
      e.preventDefault();
      this.choose(clamp(to, 0, n - 1));
    };
    addEventListener("resize", () => this.draw());
    new ResizeObserver(() => this.draw()).observe(scale);
  }

  begin(count: number) {
    this.photos = new Array<undefined>(count).fill(undefined);
    this.order = this.falls = [];
    this.path = this.chosen = undefined;
    [this.last, this.done, this.second] = [-1, 0, false];
    const live = $<HTMLCanvasElement>("live");
    live.width = live.width;
    $("scale").setAttribute("aria-valuemax", String(count));
    this.draw();
  }

  measured(i: number, photo: Photo, small?: Small, stars?: [number, number][]) {
    this.photos[i] = photo;
    this.last = i;
    if (small) this.picture(small, stars);
    this.draw();
  }

  planned(photos: Photo[], path: Float64Array, order: number[]) {
    this.photos = [...photos];
    [this.path, this.order, this.last] = [path, order, order[0] ?? -1];
    this.draw();
  }

  stacked(done: number, second: boolean) {
    [this.done, this.second] = [done, second];
    this.last = this.order[Math.min(done, this.order.length - 1)] ?? -1;
    this.draw();
  }

  grown(small: Small, noise: number, done: number, second: boolean) {
    // The second pass changes the noise only where it removes something.
    if (!second && Number.isFinite(noise)) this.falls = [...this.falls, [done, noise]];
    this.picture(small);
    this.draw();
  }

  private picture(small: Small, stars?: [number, number][]) {
    // The next session of this camera starts with the right shape.
    const shape = (small.width / small.height).toFixed(4);
    document.documentElement.style.setProperty("--shape", shape);
    localStorage.setItem("shape", shape);
    develop($("live"), small, stars);
  }

  private choose(i: number | undefined) {
    if (i === this.chosen) return;
    this.chosen = i;
    this.draw();
  }

  private draw() {
    if (this.frame || $("work").hidden) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.marks();
      this.fall();
      this.drift();
    });
  }

  private marks() {
    const { photos, chosen } = this, n = photos.length, at = chosen ?? this.last, now = photos[at];
    // Before the alignment all measured photos are lit, then those that are in the stack.
    const added = new Set(this.order.slice(0, this.done));
    const tones = photos.map((p, i) => (p?.out ? "flag" : p && (!this.order.length || added.has(i)) ? "lit" : "off"));
    ticks($("ticks"), tones);
    for (const { id, of, text } of LANES) {
      const values = photos.map((p) => (p && of(p)) || NaN);
      const used = values.filter((_, i) => !photos[i]?.out);
      lane($(`lane-${id}`), values.map((value, i) => ({ value, tone: tones[i]! })), id === "weight" ? [0, Math.max(1.4, range(used)[1])] : range(used));
      $(`now-${id}`).textContent = now && of(now) ? text(now) : "";
    }
    const scale = $("scale"), needle = $("needle");
    needle.hidden = at < 0;
    needle.style.transform = `translateX(${place(at, n, scale.clientWidth)}px)`;
    needle.classList.toggle("held", chosen !== undefined);
    const times = photos.map((p) => clock(p?.time)).filter(Boolean);
    $("from").textContent = times[0] ?? "";
    $("until").textContent = times.length > 1 ? times.at(-1)! : "";
    const words = now ? `${now.name}${now.out ? `. ${now.out}` : ""}` : "";
    $("photo").textContent = words;
    $("photo").classList.toggle("flag", !!now?.out);
    scale.setAttribute("aria-valuenow", String(at + 1));
    // A screen reader hears the values only when the user moves on the scale.
    if (chosen !== undefined && now) scale.setAttribute("aria-valuetext", [words, ...LANES.filter((l) => l.of(now)).map((l) => `${l.name} ${l.text(now)}`)].join(", "));
    else scale.setAttribute("aria-valuetext", `${n} photos`);
  }

  /** Noise of the picture, against the number of photos and the best possible fall. */
  private fall() {
    const n = this.order.length || this.photos.filter((p) => !p?.out).length, s = surface($("noise"));
    if (!s || n < 2) return;
    const { c, w, h } = s, x = (k: number) => 1 + ((k - 1) / (n - 1)) * (w - 2), y = (v: number) => h - 1.5 - v * (h - 4);
    c.lineWidth = 1;
    c.strokeStyle = INK.off;
    c.beginPath();
    for (let px = 0; px <= w; px++) c.lineTo(px, y(1 / Math.sqrt(1 + (px / w) * (n - 1))));
    c.stroke();
    const [first] = this.falls, now = this.falls.at(-1);
    $("noise-now").textContent = "";
    if (!first || !now) return;
    // One photo has the noise that the first measurement and its number of photos give.
    const one = first[1] * Math.sqrt(first[0]);
    c.strokeStyle = c.fillStyle = INK.lit;
    c.lineWidth = 2;
    c.beginPath();
    // Between two measurements the noise follows a power of the number of photos.
    this.falls.forEach(([k, v], i) => {
      const [from, before] = this.falls[i - 1] ?? [k, v], power = k > from ? Math.log(v / before) / Math.log(k / from) : 0;
      for (let step = 1; step <= 20; step++) {
        const at = from + ((k - from) * step) / 20;
        c.lineTo(x(at), y((before / one) * (at / from) ** power));
      }
    });
    c.stroke();
    c.beginPath();
    c.arc(x(now[0]), y(now[1] / one), 3.5, 0, 7);
    c.fill();
    if (now[0] > 1) $("noise-now").textContent = `${(one / now[1]).toFixed(1)} times lower`;
  }

  /** The way of the stars over the sensor, one point for each photo. */
  private drift() {
    const s = surface($("drift")), { path } = this;
    if (!s) return;
    const points = path ? this.order.map((i) => [path[2 * i]!, path[2 * i + 1]!] as const).filter((p) => Number.isFinite(p[0])) : [];
    $("drift-now").textContent = "";
    $("drift-size").textContent = "";
    if (points.length < 2) return;
    const { c, w, h } = s, foot = 20, edge = 6;
    const [xs, ys] = [points.map((p) => p[0]), points.map((p) => p[1])];
    const [left, top] = [Math.min(...xs), Math.min(...ys)], [wide, tall] = [Math.max(...xs) - left, Math.max(...ys) - top];
    const k = Math.min((w - 2 * edge) / Math.max(wide, 1), (h - foot - 2 * edge) / Math.max(tall, 1));
    const spot = (i: number, r: number) => {
      c.beginPath();
      c.arc(edge + (points[i]![0] - left) * k, edge + (points[i]![1] - top) * k, r, 0, 7);
      c.fill();
    };
    points.forEach((_, i) => {
      c.fillStyle = i < this.done || this.second ? INK.lit : INK.off;
      spot(i, 1.7);
    });
    c.fillStyle = INK.lit;
    spot(Math.min(this.done, points.length - 1), 4);
    // A length for comparison.
    const most = (w * 0.4) / k, power = 10 ** Math.floor(Math.log10(most)), unit = [5, 2, 1].find((f) => f * power <= most)! * power;
    c.fillStyle = INK.dim;
    c.fillRect(edge, h - 8, unit * k, 1.5);
    const size = $("drift-size");
    size.textContent = `${unit < 1 ? unit.toFixed(1) : unit} px`;
    size.style.left = `${edge + unit * k + 8}px`;
    const [a, b] = [points[0]!, points.at(-1)!], far = Math.hypot(b[0] - a[0], b[1] - a[1]);
    $("drift-now").textContent = `${far < 10 ? far.toFixed(1) : Math.round(far)} px`;
  }
}

/** The photos that are not in the stack, with the reason. */
export function listRejected(box: HTMLElement, rejected: { name: string; reason: string }[]) {
  box.hidden = !rejected.length;
  if (box.querySelectorAll("li").length === rejected.length) return;
  box.querySelector("summary")!.textContent = `${rejected.length} photo${rejected.length === 1 ? "" : "s"} left out`;
  box.querySelector("ul")!.replaceChildren(...rejected.map((r) => element("li", {}, r.name, ": ", r.reason)));
}
