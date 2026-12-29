// Marks on the picture: the place of a picked colour, and the edit points with their circles.
import { element } from "./dom";

/** A mark. Positions and the radius are shares of the shown picture, the radius of its width. */
export type Spot = { layer: number; x: number; y: number; r?: number; on: boolean };
export type Held = { layer: number; part: "move" | "size"; dx: number; dy: number };

/** Half the width of a fingertip on the screen. */
const NEAR = 24;
/** The handle sits on the circle at the lower right. For a small circle it stands clear of the centre. */
const CORNER = Math.SQRT1_2;
const handle = (radius: number) => CORNER * Math.max(radius, 1.9 * NEAR);

export class Points {
  private spots: Spot[] = [];

  constructor(private box: HTMLElement, private view: HTMLElement) {}

  show(spots: Spot[]) {
    this.spots = spots;
    const { width, height } = this.view.getBoundingClientRect(), long = width / (height || 1);
    const place = (e: HTMLElement, x: number, y: number) => {
      Object.assign(e.style, { left: `${x * 100}%`, top: `${y * 100}%` });
      return e;
    };
    this.box.replaceChildren(...spots.flatMap(({ x, y, r, on }) => {
      const pin = place(element("i", { className: `${r === undefined ? "spot" : "pin"}${on ? " on" : ""}` }), x, y);
      if (r === undefined || !on) return [pin];
      const circle = place(element("i", { className: "circle" }), x, y);
      Object.assign(circle.style, { width: `${200 * r}%`, height: `${200 * r * long}%` });
      return [circle, pin, place(element("i", { className: "grip" }), x + handle(r * width) / width, y + handle(r * width) / height)];
    }));
  }

  /** The part under a finger. The chosen point comes first, and its centre wins over its circle. */
  hit(x: number, y: number): Held | undefined {
    const { width, height } = this.view.getBoundingClientRect();
    const far = (s: Spot) => Math.hypot((x - s.x) * width, (y - s.y) * height);
    const held = (s: Spot, part: Held["part"]): Held => ({ layer: s.layer, part, dx: x - s.x, dy: y - s.y });
    const chosen = this.spots.find((s) => s.on), round = (s: Spot) => (s.r ?? 0) * width;
    if (chosen) {
      const out = handle(round(chosen)), grip = Math.hypot((x - chosen.x) * width - out, (y - chosen.y) * height - out);
      if (chosen.r !== undefined && grip < NEAR && grip < far(chosen)) return held(chosen, "size");
      if (far(chosen) < NEAR) return held(chosen, "move");
    }
    const other = this.spots.filter((s) => far(s) < NEAR).sort((a, b) => far(a) - far(b))[0];
    if (other) return held(other, "move");
    return chosen?.r !== undefined && Math.abs(far(chosen) - round(chosen)) < NEAR * 0.7 ? held(chosen, "size") : undefined;
  }

  /** Says if a place lies in the circle of the chosen point. A small circle has room for two fingers around it. */
  inside(x: number, y: number): boolean {
    const { width, height } = this.view.getBoundingClientRect(), s = this.spots.find((s) => s.on);
    return !!s && s.r !== undefined && Math.hypot((x - s.x) * width, (y - s.y) * height) < Math.max(70, s.r * width);
  }
}
