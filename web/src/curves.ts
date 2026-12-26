// The curve editor: a chart of the brightness below the layer, and a smooth curve through
// points that the user drags.
import { button, choice, element, pressed, row } from "./dom";
import { CURVES, curve, straight } from "./layers";
import type { Curves, Point } from "./layers";

const BINS = 512;
const COLOURS = ["#e0483a", "#35b45c", "#3f82f0"];
const CHANNELS = ["All", "Red", "Green", "Blue"];
/** Reach of a finger in pixels, and the distance outside the chart that removes a point. */
const REACH = 24, OUT = 36;
/** Smallest distance between two points. */
const GAP = 0.0005;

const inside = (v: number, low = 0, high = 1) => Math.min(high, Math.max(low, v));

export class CurveEditor {
  counts = new Uint32Array(3 * BINS);
  private curves: Curves = straight();
  private channel = 0;
  private chosen = 0;
  private span = 1;
  private canvas = element("canvas", { tabIndex: 0, role: "img", ariaLabel: "Curve over the histogram. Dark is left. Use the number fields to move a point." });
  private channels: HTMLButtonElement[];
  private presets: HTMLSelectElement;
  private zoom: HTMLButtonElement;
  private remove: HTMLButtonElement;
  private inputs: HTMLInputElement[];

  constructor(box: HTMLElement, private changed: (c: Curves, done: boolean) => void) {
    this.channels = CHANNELS.map((name, i) => button(name, () => {
      this.channel = i;
      this.chosen = 0;
      this.draw(this.curves);
    }));
    const presets = choice("Ready-made curve", "curve-preset", [["", [["", "Choose"], ...CURVES.map(([name]): [string, string] => [name, name])]]], (name) => {
      const found = CURVES.find((c) => c[0] === name);
      if (found) this.set(found[1].map((p) => [...p]), 0, true);
    });
    this.presets = presets.select;
    this.inputs = ["Input", "Output"].map((_, axis) => {
      const input = element("input", { type: "number", id: `curve-${axis}`, min: "0", max: "1", step: "0.005", inputMode: "decimal" });
      input.onchange = () => {
        const p: Point = [...this.points[this.chosen]!];
        if (Number.isFinite(input.valueAsNumber)) p[axis] = input.valueAsNumber;
        this.place(p, true);
      };
      return input;
    });
    this.remove = button("Remove point", () => this.drop());
    this.zoom = button("Zoom shadows", () => {
      this.span = this.span === 1 ? 0.1 : 1;
      this.draw(this.curves);
    });
    box.append(
      row("choices", ...this.channels), row("chart curve", this.canvas),
      row("numbers two", ...this.inputs.map((input, i) => row("", element("label", { htmlFor: input.id, textContent: ["Input", "Output"][i] }), input))),
      row("choices", this.zoom, this.remove, button("Clear", () => this.set(straight()[0], 0, true))), presets.box,
    );
    this.drag();
    new ResizeObserver(() => this.draw(this.curves)).observe(this.canvas);
  }

  private get points(): Point[] {
    return this.curves[this.channel]!;
  }

  private set(points: Point[], chosen: number, done: boolean) {
    const curves = this.curves.map((c, i) => (i === this.channel ? points : c)) as Curves;
    this.chosen = chosen;
    this.draw(curves);
    this.changed(curves, done);
  }

  /** Moves the chosen point between its neighbours. */
  private place([x, y]: Point, done: boolean) {
    const i = this.chosen, p = this.points;
    const to: Point = [inside(x, p[i - 1] ? p[i - 1]![0] + GAP : 0, p[i + 1] ? p[i + 1]![0] - GAP : 1), inside(y)];
    this.set(p.map((q, k) => (k === i ? to : q)), i, done);
  }

  /** A curve keeps at least two points. */
  private drop() {
    if (this.points.length > 2) this.set(this.points.filter((_, k) => k !== this.chosen), Math.max(0, this.chosen - 1), true);
  }

  private drag() {
    let held = false;
    let without: Point[] | undefined;
    const at = (e: PointerEvent) => {
      const box = this.canvas.getBoundingClientRect();
      return { x: ((e.clientX - box.left) / box.width) * this.span, y: 1 - (e.clientY - box.top) / box.height, box };
    };
    this.canvas.onpointerdown = (e) => {
      const { x, y, box } = at(e);
      const far = (p: Point) => Math.hypot(((p[0] - x) / this.span) * box.width, (p[1] - y) * box.height);
      const near = this.points.reduce((best, p, i) => (far(p) < far(this.points[best]!) ? i : best), 0);
      this.canvas.setPointerCapture(e.pointerId);
      held = true;
      without = undefined;
      if (far(this.points[near]!) < REACH) {
        this.chosen = near;
        return this.draw(this.curves);
      }
      // A new point starts on the curve, so nothing jumps.
      const own = curve(this.points)(x);
      const p: Point = [x, Math.abs(own - y) * box.height < REACH ? own : inside(y)];
      if (this.points.some((q) => Math.abs(q[0] - x) < 2 * GAP)) return;
      const next = [...this.points, p].sort((a, b) => a[0] - b[0]);
      this.set(next, next.indexOf(p), false);
    };
    this.canvas.onpointermove = (e) => {
      if (!held) return;
      const { x, y, box } = at(e);
      const out = OUT / box.height;
      const leaves = (y < -out || y > 1 + out) && (without?.length ?? this.points.length) > 2;
      if (leaves && !without) {
        without = this.points;
        const i = this.chosen;
        this.set(without.filter((_, k) => k !== i), i, false);
      } else if (!leaves) {
        if (without) {
          this.curves = this.curves.map((c, i) => (i === this.channel ? without! : c)) as Curves;
          without = undefined;
        }
        this.place([x, y], false);
      }
    };
    this.canvas.onpointerup = this.canvas.onpointercancel = () => {
      if (!held) return;
      held = false;
      this.chosen = Math.min(this.chosen, this.points.length - 1);
      this.draw(this.curves);
      this.changed(this.curves, true);
    };
    this.canvas.onkeydown = (e) => {
      const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
      if (e.key === "Delete" || e.key === "Backspace") this.drop();
      else if (step) {
        const [x, y] = this.points[this.chosen]!;
        this.place([x + step[0]! * 0.01 * this.span, y + step[1]! * 0.01], true);
      } else return;
      e.preventDefault();
    };
  }

  draw(curves: Curves) {
    this.curves = curves;
    const { clientWidth: w, clientHeight: h } = this.canvas;
    this.chosen = Math.min(this.chosen, this.points.length - 1);
    const p = this.points[this.chosen]!;
    this.inputs.forEach((input, i) => (input.value = String(Math.round(p[i]! * 10000) / 10000)));
    this.channels.forEach((b, i) => pressed(b, i === this.channel));
    pressed(this.zoom, this.span !== 1);
    this.remove.disabled = this.points.length <= 2;
    const same = CURVES.find(([, points]) => JSON.stringify(points) === JSON.stringify(this.points));
    this.presets.value = same?.[0] ?? "";
    if (!w) return;

    const k = devicePixelRatio || 1;
    [this.canvas.width, this.canvas.height] = [Math.round(w * k), Math.round(h * k)];
    const c = this.canvas.getContext("2d")!;
    c.scale(k, k);
    c.strokeStyle = "#ffffff30";
    c.lineWidth = 1;
    c.beginPath();
    for (const t of [0.25, 0.5, 0.75]) {
      c.moveTo(t * w, 0);
      c.lineTo(t * w, h);
      c.moveTo(0, t * h);
      c.lineTo(w, t * h);
    }
    c.moveTo(0, h);
    c.lineTo(w, h - this.span * h);
    c.stroke();

    const bins = Math.round(BINS * this.span), top = Math.log1p(Math.max(1, ...this.counts));
    c.globalCompositeOperation = "lighter";
    COLOURS.forEach((colour, j) => {
      c.fillStyle = colour;
      c.globalAlpha = this.channel === 0 || this.channel === j + 1 ? 0.45 : 0.1;
      c.beginPath();
      c.moveTo(0, h);
      for (let i = 0; i < bins; i++) c.lineTo(((i + 0.5) / bins) * w, h - (Math.log1p(this.counts[j * BINS + i]!) / top) * h * 0.9);
      c.lineTo(w, h);
      c.fill();
    });
    c.globalCompositeOperation = "source-over";
    c.globalAlpha = 1;
    this.curves.forEach((points, i) => {
      const own = i === this.channel;
      if (!own && JSON.stringify(points) === JSON.stringify(straight()[0])) return;
      const f = curve(points);
      c.strokeStyle = i === 0 ? "#f6dfae" : COLOURS[i - 1]!;
      c.globalAlpha = own ? 1 : 0.5;
      c.lineWidth = own ? 2.5 : 1.5;
      c.beginPath();
      for (let x = 0; x <= w; x++) c.lineTo(x, h - f((x / w) * this.span) * h);
      c.stroke();
    });
    c.globalAlpha = 1;
    this.points.forEach(([x, y], i) => {
      if (x > this.span) return;
      c.beginPath();
      c.arc((x / this.span) * w, h - y * h, i === this.chosen ? 7 : 5, 0, 7);
      c.fillStyle = i === this.chosen ? "#f6dfae" : "#0f1a2e";
      c.fill();
      c.lineWidth = 2;
      c.strokeStyle = "#fff";
      c.stroke();
    });
  }
}
