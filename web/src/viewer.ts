// The picture area: fits the picture, zooms, pans, and shows the crop frame.
import { clamp, draggable } from "./dom";

type Crop = [number, number, number, number];
type Phase = "start" | "move" | "end" | "cancel";

type Hooks = {
  cropped(c: Crop, done: boolean): void;
  /** The zoom or the position has changed. The number is picture pixels to screen pixels. */
  zoomed(scale: number): void;
  /** Position of a mouse or pen over the picture, from 0 to 1. Nothing when it leaves. */
  hover(x?: number, y?: number): void;
  twoTap(): void;
};

export class Viewer {
  private zoom = 1;
  private at = { x: 0, y: 0 };
  private fit = { w: 1, h: 1 };
  private size = { w: 1, h: 1 };
  /** Width of the shown picture in the saved file. */
  private full = 1;
  private fingers = new Map<number, { x: number; y: number }>();
  private tapped = 0;
  private two = { since: 0, still: false };
  private crop: Crop | undefined;
  private touching = false;
  /** Width to height of the crop, both as shares of the picture. Nothing means free. */
  ratio: number | undefined;
  /** Takes over touches with one finger. Positions go from 0 to 1 over the shown picture. */
  touch: ((phase: Phase, x: number, y: number) => void) | undefined;

  constructor(private stage: HTMLElement, private sheet: HTMLElement, private frame: HTMLElement, private hooks: Hooks) {
    new ResizeObserver(() => this.layout()).observe(stage);
    draggable(stage);
    stage.addEventListener("pointerdown", (e) => this.down(e));
    stage.addEventListener("pointermove", (e) => this.move(e));
    stage.addEventListener("pointerleave", () => hooks.hover());
    for (const name of ["pointerup", "pointercancel"] as const) stage.addEventListener(name, (e) => this.up(e, name === "pointerup"));
    stage.addEventListener("wheel", (e) => {
      e.preventDefault();
      this.zoomAt(Math.exp(-e.deltaY / 300), e.clientX, e.clientY);
    }, { passive: false });
    this.cropHandles();
  }

  /** Size of the preview in pixels, and its width in the saved file. */
  resize(w: number, h: number, full: number) {
    this.full = full;
    if (w === this.size.w && h === this.size.h) return;
    this.size = { w, h };
    this.reset();
  }

  reset() {
    this.zoom = 1;
    this.at = { x: 0, y: 0 };
    this.layout();
  }

  /** Fills the window without empty edges. */
  fill() {
    const { clientWidth: w, clientHeight: h } = this.stage;
    this.at = { x: 0, y: 0 };
    this.zoom = Math.max(1, w / this.fit.w, h / this.fit.h);
    this.layout();
  }

  /** Zooms around the centre. */
  by(factor: number) {
    const b = this.stage.getBoundingClientRect();
    this.zoomAt(factor, b.left + b.width / 2, b.top + b.height / 2);
  }

  /** One pixel of the file on one pixel of the screen. */
  actual() {
    this.by(1 / this.scale);
  }

  /** The part of the picture inside the window: left, top, right, bottom from 0 to 1. */
  get visible(): Crop {
    const { clientWidth: w, clientHeight: h } = this.stage, [fw, fh] = [this.fit.w * this.zoom, this.fit.h * this.zoom];
    const part = (view: number, own: number, at: number) => [(own - view) / 2 - at, (own + view) / 2 - at].map((v) => clamp(v / own)) as [number, number];
    const [[l, r], [t, b]] = [part(w, fw, this.at.x), part(h, fh, this.at.y)];
    return [l, t, r, b];
  }

  /** Screen pixels for one pixel of the file. */
  get scale(): number {
    return (this.fit.w * this.zoom * devicePixelRatio) / this.full;
  }

  showCrop(c: Crop | undefined) {
    if (!!c !== !!this.crop) this.reset();
    this.crop = c;
    this.frame.hidden = !c;
    this.layout();
    this.drawCrop();
  }

  private layout() {
    const { clientWidth: w, clientHeight: h } = this.stage;
    if (!w || !h) return;
    // Room for the handles.
    const edge = this.crop ? 52 : Math.min(28, w * 0.02);
    const k = Math.min((w - edge) / this.size.w, (h - edge) / this.size.h);
    this.fit = { w: this.size.w * k, h: this.size.h * k };
    const limit = (view: number, own: number) => Math.max(0, (own * this.zoom - view) / 2 + (this.zoom > 1 ? 40 : 0));
    const [mx, my] = [limit(w, this.fit.w), limit(h, this.fit.h)];
    this.at = { x: clamp(this.at.x, -mx, mx), y: clamp(this.at.y, -my, my) };
    Object.assign(this.sheet.style, {
      width: `${this.fit.w}px`, height: `${this.fit.h}px`,
      left: `${(w - this.fit.w) / 2}px`, top: `${(h - this.fit.h) / 2}px`,
      transform: `translate(${this.at.x}px, ${this.at.y}px) scale(${this.zoom})`,
    });
    this.sheet.classList.toggle("near", this.scale > 2);
    this.hooks.zoomed(this.scale);
  }

  private zoomAt(factor: number, clientX: number, clientY: number) {
    if (this.crop) return;
    const box = this.stage.getBoundingClientRect();
    const [x, y] = [clientX - box.left - box.width / 2, clientY - box.top - box.height / 2];
    // Up to four screen pixels for each pixel of the file.
    const next = clamp(this.zoom * factor, 1, Math.max(8, (4 * this.zoom) / this.scale));
    const k = next / this.zoom;
    this.at = { x: x - (x - this.at.x) * k, y: y - (y - this.at.y) * k };
    this.zoom = next;
    this.layout();
  }

  private place(e: PointerEvent): [number, number] {
    const box = this.sheet.getBoundingClientRect();
    return [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height];
  }

  private down(e: PointerEvent) {
    // A new first finger ends touches whose end was lost.
    if (e.isPrimary) this.fingers.clear();
    this.fingers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (this.fingers.size === 2) this.two = { since: e.timeStamp, still: true };
    if (this.crop) return;
    this.stage.setPointerCapture(e.pointerId);
    if (this.fingers.size > 1) {
      // A second finger means zoom, not paint.
      if (this.touching) this.touch?.("cancel", 0, 0);
      this.touching = false;
      return void (this.tapped = 0);
    }
    if (this.touch) {
      this.touching = true;
      return this.touch("start", ...this.place(e));
    }
    if (e.timeStamp - this.tapped < 300) {
      this.tapped = 0;
      if (this.zoom > 1) this.reset();
      else this.zoomAt(3, e.clientX, e.clientY);
    } else this.tapped = e.timeStamp;
  }

  private up(e: PointerEvent, done: boolean) {
    if (!this.fingers.has(e.pointerId)) return;
    if (this.touching) {
      this.touching = false;
      this.touch?.(done ? "end" : "cancel", ...this.place(e));
    }
    this.fingers.delete(e.pointerId);
    if (this.fingers.size === 0 && this.two.still && done) {
      if (e.timeStamp - this.two.since < 300) this.hooks.twoTap();
      this.two.still = false;
    }
  }

  private move(e: PointerEvent) {
    const old = this.fingers.get(e.pointerId);
    if (e.pointerType !== "touch" || this.touching) this.hooks.hover(...this.place(e));
    if (!old || this.crop) return;
    if (this.touching) return this.touch?.("move", ...this.place(e));
    const now = { x: e.clientX, y: e.clientY };
    if (Math.hypot(now.x - old.x, now.y - old.y) > 6) this.tapped = 0;
    if (Math.hypot(now.x - old.x, now.y - old.y) > 3) this.two.still = false;
    // Small movements add up, so a still finger keeps its first position.
    if (this.two.still && this.fingers.size > 1) return;
    const other = [...this.fingers].find(([id]) => id !== e.pointerId)?.[1];
    this.fingers.set(e.pointerId, now);
    const share = other ? 0.5 : 1;
    this.at = { x: this.at.x + (now.x - old.x) * share, y: this.at.y + (now.y - old.y) * share };
    if (other) {
      const far = (p: { x: number; y: number }) => Math.max(20, Math.hypot(p.x - other.x, p.y - other.y));
      this.zoomAt(far(now) / far(old), (now.x + other.x) / 2, (now.y + other.y) / 2);
    } else this.layout();
  }

  private drawCrop() {
    if (!this.crop) return;
    const [l, t, r, b] = this.crop.map((v) => v * 100) as Crop;
    Object.assign(this.frame.style, { left: `${l}%`, top: `${t}%`, width: `${r - l}%`, height: `${b - t}%` });
  }

  private cropHandles() {
    const LEAST = 0.05;
    const shift = (corner: string, dx: number, dy: number) => {
      let [l, t, r, b] = this.crop!;
      if (!corner) {
        dx = clamp(dx, -l, 1 - r);
        dy = clamp(dy, -t, 1 - b);
        [l, r, t, b] = [l + dx, r + dx, t + dy, b + dy];
      } else {
        const left = corner[0] === "l", top = corner[1] === "t";
        // Room from the opposite corner, which stays.
        const [mw, mh] = [left ? r : 1 - l, top ? b : 1 - t];
        let w = clamp(r - l + (left ? -dx : dx), LEAST, mw), h = clamp(b - t + (top ? -dy : dy), LEAST, mh);
        if (this.ratio) {
          w = Math.min(Math.abs(dx) > Math.abs(dy) ? w : h * this.ratio, mw, mh * this.ratio);
          h = w / this.ratio;
        }
        if (left) l = r - w;
        else r = l + w;
        if (top) t = b - h;
        else b = t + h;
      }
      this.crop = [l, t, r, b];
      this.drawCrop();
    };
    let held: { corner: string; x: number; y: number } | undefined;
    this.frame.addEventListener("pointerdown", (e) => {
      this.frame.setPointerCapture(e.pointerId);
      held = { corner: (e.target as HTMLElement).dataset.corner ?? "", x: e.clientX, y: e.clientY };
    });
    this.frame.addEventListener("pointermove", (e) => {
      if (!held || !this.crop) return;
      shift(held.corner, (e.clientX - held.x) / this.fit.w, (e.clientY - held.y) / this.fit.h);
      [held.x, held.y] = [e.clientX, e.clientY];
      this.hooks.cropped(this.crop, false);
    });
    for (const name of ["pointerup", "pointercancel"] as const) {
      this.frame.addEventListener(name, () => {
        if (held && this.crop) this.hooks.cropped(this.crop, true);
        held = undefined;
      });
    }
    this.frame.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key];
      if (!step || !this.crop) return;
      e.preventDefault();
      shift((e.target as HTMLElement).dataset.corner ?? "", step[0]!, step[1]!);
      this.hooks.cropped(this.crop, true);
    });
  }
}
