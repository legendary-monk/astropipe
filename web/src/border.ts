// Corrects the border between sky and landscape: the user paints on the picture.
import type { Stroke } from "./store";

/** Position of the picture in the sensor frame, and its quarter turns on the screen. */
export type Place = { x: number; y: number; width: number; height: number; turn: number };

const COLOURS = { sky: "#7db4ff", land: "#ffb86b" };
/** Radius of the brush on the screen in CSS pixels. Zooming in makes the brush finer. */
const BRUSH = 13;

export class Border {
  strokes: Stroke[] = [];
  private brush: "sky" | "land" | undefined;
  private place: Place = { x: 0, y: 0, width: 1, height: 1, turn: 0 };

  constructor(private canvas: HTMLCanvasElement, private changed: () => void) {
    let open: Stroke | undefined;
    canvas.addEventListener("pointerdown", (e) => {
      if (!this.brush) return;
      // The picture must not move at the same time.
      e.stopPropagation();
      canvas.setPointerCapture(e.pointerId);
      const box = canvas.getBoundingClientRect();
      const across = this.place.turn % 2 ? this.place.height : this.place.width;
      open = { points: [this.point(e)], radius: (BRUSH / box.width) * across, sky: this.brush === "sky" };
      this.strokes.push(open);
      this.draw();
    });
    canvas.addEventListener("pointermove", (e) => {
      if (!open) return;
      e.stopPropagation();
      open.points.push(this.point(e));
      this.draw();
    });
    for (const name of ["pointerup", "pointercancel"] as const) {
      canvas.addEventListener(name, () => {
        if (open) this.changed();
        open = undefined;
      });
    }
  }

  /** Starts or ends painting. */
  use(brush: "sky" | "land" | undefined) {
    this.brush = brush;
    this.canvas.style.pointerEvents = brush ? "auto" : "none";
  }

  show(place: Place | undefined) {
    this.canvas.hidden = !place;
    if (!place) return this.use(undefined);
    this.place = place;
    this.draw();
  }

  /** Screen position to sensor pixels. */
  private point(e: PointerEvent): [number, number] {
    const box = this.canvas.getBoundingClientRect();
    const [u, v] = [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height];
    const { x, y, width, height, turn } = this.place;
    const [a, b] = [[u, v], [v, 1 - u], [1 - u, 1 - v], [1 - v, u]][turn] as [number, number];
    return [x + a * width, y + b * height];
  }

  private draw() {
    const { x, y, width, height, turn } = this.place;
    const k = Math.min(1, 1200 / Math.max(width, height));
    const [w, h] = turn % 2 ? [height, width] : [width, height];
    [this.canvas.width, this.canvas.height] = [Math.round(w * k), Math.round(h * k)];
    const c = this.canvas.getContext("2d")!;
    c.scale(k, k);
    c.globalAlpha = 0.6;
    c.lineCap = c.lineJoin = "round";
    for (const s of this.strokes) {
      c.strokeStyle = s.sky ? COLOURS.sky : COLOURS.land;
      c.lineWidth = 2 * s.radius;
      c.beginPath();
      const at = ([px, py]: [number, number], beside = 0): [number, number] => {
        const [a, b] = [(px - x) / width, (py - y) / height];
        const [u, v] = [[a, b], [1 - b, a], [1 - a, 1 - b], [b, 1 - a]][turn] as [number, number];
        return [u * w + beside, v * h];
      };
      for (const p of s.points) c.lineTo(...at(p));
      // A single point must be visible too.
      c.lineTo(...at(s.points.at(-1)!, 0.1));
      c.stroke();
    }
  }
}
