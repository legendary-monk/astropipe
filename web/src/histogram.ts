// The histogram tool: shows the brightness of all pixels and moves the black point, the
// midtone and the white point, for all colours or for one.
import { numberField } from "./dom";
import type { Levels } from "./tools";

const BINS = 512;
const NEUTRAL: Levels = [0, 0.5, 1];
const COLOURS = ["#e0483a", "#35b45c", "#3f82f0"];
const CHANNELS = ["All", "Red", "Green", "Blue"];
const POINTS = ["Black", "Midtone", "White"];

/** The same curve as in the core. */
export function brightness(v: number, [black, middle, white]: Levels): number {
  const x = Math.min(1, Math.max(0, (v - black) / Math.max(0.001, white - black)));
  const m = Math.min(0.999, Math.max(0.001, middle));
  return ((m - 1) * x) / ((2 * m - 1) * x - m);
}

export class Histogram {
  /** Pixels per brightness step before the levels: red, green, blue. */
  counts = new Uint32Array(3 * BINS);
  private levels: Levels[] = [];
  private channel = 0;
  /** Brightness at the right edge. */
  private span = 1;
  private log = true;
  private canvas = document.createElement("canvas");
  private points: HTMLElement[] = [];
  private fields: ReturnType<typeof numberField>[] = [];
  private channelButtons: HTMLButtonElement[] = [];
  private zoomButton: HTMLButtonElement;
  private logButton: HTMLButtonElement;
  private note = document.createElement("p");

  constructor(box: HTMLElement, private changed: (levels: Levels[], done: boolean) => void, id = "level") {
    const row = (name: string) => Object.assign(document.createElement("div"), { className: name });
    const button = (text: string, action: () => void) => {
      const b = Object.assign(document.createElement("button"), { type: "button", textContent: text });
      b.onclick = action;
      return b;
    };

    const channels = row("choices");
    this.channelButtons = CHANNELS.map((name, i) => button(name, () => {
      // A typed number belongs to the old channel. Not every browser moves the focus to a button.
      this.fields.forEach((f) => f.input.blur());
      this.channel = i;
      this.draw(this.levels);
    }));
    channels.append(...this.channelButtons);

    const chart = row("chart"), strip = row("strip");
    this.canvas.setAttribute("role", "img");
    this.canvas.setAttribute("aria-label", "Histogram. Dark is left.");
    this.points = POINTS.map((_, i) => this.point(i, strip));
    strip.append(...this.points);
    chart.append(this.canvas, strip);

    const numbers = row("numbers");
    this.fields = POINTS.map((name, i) => {
      const field = numberField(`${id}-${i}`, (v) => {
        if (Number.isFinite(v)) this.move(i, v, true);
        else this.draw(this.levels);
      });
      const cell = row("");
      cell.append(Object.assign(document.createElement("label"), { htmlFor: field.input.id, textContent: name }), field.input);
      return field;
    });
    numbers.append(...this.fields.map((f) => f.input.parentElement!));

    this.zoomButton = button("Zoom shadows", () => {
      this.span = this.span === 1 ? 0.25 : 1;
      this.draw(this.levels);
    });
    this.logButton = button("Log scale", () => {
      this.log = !this.log;
      this.draw(this.levels);
    });
    const views = row("choices");
    views.append(this.zoomButton, this.logButton);
    const actions = row("choices");
    actions.append(button("Auto black", () => this.autoBlack()), button("Clear levels", () => this.set(this.channel, [...NEUTRAL], true)));

    const help = document.createElement("p");
    help.textContent = "Put the black point just left of the peak: that peak is the sky. Move the midtone left to lift faint nebulae. Single colours correct a tint.";
    box.append(channels, chart, views, this.note, numbers, actions, help);
    new ResizeObserver(() => this.draw(this.levels)).observe(this.canvas);
  }

  private point(i: number, strip: HTMLElement): HTMLElement {
    // The number fields serve the keyboard and screen readers.
    const p = Object.assign(document.createElement("div"), { className: "point", ariaHidden: "true" });
    let held = false;
    let offset = 0;
    p.onpointerdown = (e) => {
      p.setPointerCapture(e.pointerId);
      const box = p.getBoundingClientRect();
      offset = e.clientX - box.left - box.width / 2;
      held = true;
    };
    const place = (e: PointerEvent) => {
      const box = strip.getBoundingClientRect();
      const v = Math.min(1, Math.max(0, (e.clientX - offset - box.left) / box.width)) * this.span;
      const [black, , white] = this.levels[this.channel]!;
      return i === 1 ? (v - black) / (white - black) : v;
    };
    p.onpointermove = (e) => held && this.move(i, place(e), false);
    p.onpointerup = p.onpointercancel = () => {
      if (held) this.changed(this.levels, true);
      held = false;
    };
    return p;
  }

  private move(i: number, v: number, done: boolean) {
    const next = [...this.levels[this.channel]!] as Levels;
    const [low, high] = [[0, next[2] - 0.02], [0.01, 0.99], [next[0] + 0.02, 1]][i] as [number, number];
    next[i] = Math.min(high, Math.max(low, v));
    this.set(this.channel, next, done);
  }

  private set(channel: number, l: Levels, done: boolean) {
    const levels = this.levels.map((old, i) => (i === channel ? l : old));
    this.draw(levels);
    this.changed(levels, done);
  }

  /** Pixels per step of the chosen colour, or of all colours. */
  private own(): number[] {
    return Array.from({ length: BINS }, (_, i) => [0, 1, 2].reduce((sum, c) => sum + (this.channel === 0 || this.channel === c + 1 ? this.counts[c * BINS + i]! : 0), 0));
  }

  /** Cuts only the empty part at the left and one pixel in a thousand. */
  private autoBlack() {
    const own = this.own();
    const limit = own.reduce((a, b) => a + b, 0) / 1000;
    let sum = 0, i = 0;
    while (i < BINS - 1 && (sum += own[i]!) <= limit) i++;
    this.move(0, i / BINS, true);
  }

  draw(levels: Levels[]) {
    this.levels = levels;
    const l = levels[this.channel];
    const { clientWidth: w, clientHeight: h } = this.canvas;
    if (!l || !w) return;
    const [black, middle, white] = l;
    [black, black + middle * (white - black), white].forEach((v, i) => {
      this.points[i]!.style.left = `${Math.min(1, v / this.span) * 100}%`;
      this.points[i]!.hidden = v > this.span * 1.001;
    });
    this.fields.forEach((f, i) => f.show(l[i]!, 3));
    this.channelButtons.forEach((b, i) => b.setAttribute("aria-pressed", String(i === this.channel)));
    this.zoomButton.setAttribute("aria-pressed", String(this.span !== 1));
    this.logButton.setAttribute("aria-pressed", String(this.log));

    const own = this.own();
    const total = own.reduce((a, b) => a + b, 0) || 1;
    const share = (from: number, to: number) => `${((own.slice(from, to).reduce((a, b) => a + b, 0) / total) * 100).toFixed(1)}%`;
    this.note.textContent = `Lost to black: ${share(0, Math.floor(black * BINS))}. Lost to white: ${share(Math.ceil(white * BINS), BINS)}.`;

    const k = devicePixelRatio || 1;
    [this.canvas.width, this.canvas.height] = [Math.round(w * k), Math.round(h * k)];
    const c = this.canvas.getContext("2d")!;
    c.scale(k, k);
    const bins = Math.round(BINS * this.span);
    const height = (n: number) => (this.log ? Math.log1p(n) : n);
    const top = height(Math.max(1, ...this.counts));
    c.globalCompositeOperation = "lighter";
    COLOURS.forEach((colour, j) => {
      c.fillStyle = colour;
      c.globalAlpha = this.channel === 0 || this.channel === j + 1 ? 0.85 : 0.2;
      c.beginPath();
      c.moveTo(0, h);
      for (let i = 0; i < bins; i++) c.lineTo(((i + 0.5) / bins) * w, h - (height(this.counts[j * BINS + i]!) / top) * (h - 6));
      c.lineTo(w, h);
      c.fill();
    });
    // How the levels change each brightness.
    c.globalCompositeOperation = "source-over";
    c.globalAlpha = 1;
    c.strokeStyle = "#f6dfae";
    c.lineWidth = 2;
    c.beginPath();
    for (let x = 0; x <= w; x += 2) c.lineTo(x, h - brightness((x / w) * this.span, l) * (h - 2) - 1);
    c.stroke();
  }
}
